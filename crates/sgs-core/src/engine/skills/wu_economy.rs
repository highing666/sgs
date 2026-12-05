//! M2-6 Wu economy 4 generals:
//! - 界陆逊 (`Qianxun`, `Lianying`)
//! - 标孙尚香 (`Jieyin`, `Xiaoji`)
//! - 鲁肃 (`Haoshi`, `Dimeng`)
//! - 太史慈 (`Tianyi`)

use crate::engine::FrameReturn;
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::skills::{
    is_phase_once_used, mark_phase_once_used, push_skill_action, seat_has_active_skill,
};
use crate::engine::tricks_single::{can_pindian, push_pindian};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, CardView, PromptKind, SelectTargetsReason, SkillSource, UsableSkillHint,
};
use crate::queries::alive_seats_in_order;
use crate::skills::{SkillId, Timing};
use crate::state::{Frame, GameState, PhaseFrame, SkillActionFrame};
use crate::types::{
    CARD_COUNT, CardId, CardKind, CardMask, CardPlay, EquipSlot, FixedVec, Gender, MoveReason,
    Phase, SEAT_COUNT, Seat, SpecialPileKind, Zone,
};

const LIANYING_STAGE_AWAIT_TARGETS: u8 = 0;
const LIANYING_STAGE_DRAW_NEXT: u8 = 1;

const HAOSHI_STAGE_DRAW: u8 = 0;
const HAOSHI_STAGE_CHECK_DISTRIBUTE: u8 = 1;
const HAOSHI_STAGE_AWAIT_DISTRIBUTE: u8 = 2;

/// Count how many `Hand(seat)` cards were lost in `move_batch_idx` IF AND ONLY IF `seat` lost its
/// last hand card in that atomic move batch (including simultaneous bidirectional swaps such as
/// `Dimeng`, where every card currently in `Hand(seat)` arrived in the same batch).
fn lianying_lost_hand_count(state: &GameState, seat: Seat, move_batch_idx: Option<u8>) -> u8 {
    let Some(idx) = move_batch_idx else {
        return 0;
    };
    let batch = &state.move_batches[usize::from(idx)];
    let lost = batch
        .entries
        .iter()
        .filter(|e| e.expected_from == Zone::Hand(seat) && e.to != Zone::Hand(seat))
        .count();
    if lost == 0 {
        return 0;
    }
    let lost_last_hand_card = state.zones.hand(seat).iter().all(|&c| {
        batch.entries.iter().any(|e| {
            e.card_id == c && e.expected_from != Zone::Hand(seat) && e.to == Zone::Hand(seat)
        })
    });
    if !lost_last_hand_card {
        return 0;
    }
    lost.min(u8::MAX as usize) as u8
}

fn qianxun_condition_met(state: &GameState, seat: Seat, subject_frame_idx: Option<u8>) -> bool {
    if state.zones.hand(seat).is_empty() {
        return false;
    }
    let Some(idx) = subject_frame_idx else {
        return false;
    };
    let Some(entry) = state.stack.get(usize::from(idx)) else {
        return false;
    };
    if entry.interrupted {
        return false;
    }
    match &entry.frame {
        Frame::DelayedTrick(f) => !f.nullified && f.seat == seat,
        Frame::SingleTrick(f) => !f.nullified && f.user != seat && f.target == seat,
        Frame::MultiTrick(f) => {
            !f.current_target_nullified
                && !f.cancel_current_target
                && f.user != seat
                && f.targets.len() == 1
                && f.targets.get(usize::from(f.target_idx)) == Some(&seat)
        }
        _ => false,
    }
}

fn xiaoji_lost_equip_count(state: &GameState, seat: Seat, move_batch_idx: Option<u8>) -> u8 {
    let Some(idx) = move_batch_idx else {
        return 0;
    };
    state.move_batches[usize::from(idx)]
        .entries
        .iter()
        .filter(|e| {
            matches!(e.expected_from, Zone::EquipmentZone(s, _) if s == seat)
                && e.to != e.expected_from
        })
        .count()
        .min(u8::MAX as usize) as u8
}

#[inline]
fn subject_draw_phase_frame(
    state: &GameState,
    seat: Seat,
    subject_frame_idx: Option<u8>,
) -> Option<&PhaseFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    if entry.interrupted {
        return None;
    }
    match &entry.frame {
        Frame::Phase(f) if f.phase == Phase::Draw && f.seat == seat => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_draw_phase_frame_mut(
    state: &mut GameState,
    seat: Seat,
    subject_frame_idx: Option<u8>,
) -> Option<&mut PhaseFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.as_mut_slice().get_mut(idx)?;
    if entry.interrupted {
        return None;
    }
    match &mut entry.frame {
        Frame::Phase(f) if f.phase == Phase::Draw && f.seat == seat => Some(f),
        _ => None,
    }
}

pub(crate) fn trigger_condition_met(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> bool {
    match (skill_id, timing) {
        (SkillId::Qianxun, Timing::BeforeTrickEffect) => {
            qianxun_condition_met(state, seat, subject_frame_idx)
        }
        (SkillId::Lianying, Timing::AfterCardsMove) => {
            lianying_lost_hand_count(state, seat, move_batch_idx) > 0
        }
        (SkillId::Xiaoji, Timing::AfterCardsMove) => {
            xiaoji_lost_equip_count(state, seat, move_batch_idx) > 0
        }
        (SkillId::Haoshi, Timing::PhaseDrawCount) => {
            subject_draw_phase_frame(state, seat, subject_frame_idx)
                .is_some_and(|pf| pf.draw_count > 0)
        }
        _ => false,
    }
}

pub(crate) fn trigger_max_repeats(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    move_batch_idx: Option<u8>,
    _subject_frame_idx: Option<u8>,
) -> u8 {
    match (skill_id, timing) {
        (SkillId::Xiaoji, Timing::AfterCardsMove) => {
            xiaoji_lost_equip_count(state, seat, move_batch_idx).max(1)
        }
        _ => 1,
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
    match (skill_id, timing) {
        (SkillId::Qianxun, Timing::BeforeTrickEffect) => {
            let mut moves: FixedVec<(CardId, Zone, Option<CardKind>), CARD_COUNT> = FixedVec::new();
            for &c in state.zones.hand(seat) {
                moves.push((c, Zone::SpecialPile(seat, SpecialPileKind::Qianxun), None));
            }
            if !moves.is_empty() {
                push_move_cards(state, moves.as_slice(), MoveReason::PutSpecial, Some(seat));
            }
        }
        (SkillId::Lianying, Timing::AfterCardsMove) => {
            let lost = lianying_lost_hand_count(state, seat, move_batch_idx);
            let alive_count = alive_seats_in_order(state, seat).len() as u8;
            let max_targets = lost.min(alive_count);
            if max_targets > 0 {
                push_skill_action(
                    state,
                    SkillActionFrame {
                        skill_id: SkillId::Lianying,
                        owner: seat,
                        stage: LIANYING_STAGE_AWAIT_TARGETS,
                        aux: [max_targets, 0, 0, 0],
                        ..SkillActionFrame::default()
                    },
                );
            }
        }
        (SkillId::Xiaoji, Timing::AfterCardsMove) => {
            push_draw_cards(state, seat, 2, sink);
        }
        (SkillId::Haoshi, Timing::PhaseDrawCount) => {
            if let Some(pf) = subject_draw_phase_frame_mut(state, seat, subject_frame_idx) {
                let total_draw = pf.draw_count.saturating_add(2);
                pf.draw_count = 0;
                push_skill_action(
                    state,
                    SkillActionFrame {
                        skill_id: SkillId::Haoshi,
                        owner: seat,
                        stage: HAOSHI_STAGE_DRAW,
                        aux: [total_draw, 0, 0, 0],
                        ..SkillActionFrame::default()
                    },
                );
            }
        }
        _ => {}
    }
}

fn is_valid_jieyin_target(state: &GameState, actor: Seat, target: Seat) -> bool {
    let p = &state.players[target.index()];
    target != actor && p.alive && p.gender == Gender::Male && p.hp < p.max_hp
}

fn can_use_jieyin(state: &GameState, seat: Seat) -> bool {
    seat_has_active_skill(state, seat, SkillId::Jieyin)
        && !is_phase_once_used(state, seat, SkillId::Jieyin)
        && state.zones.hand(seat).len() >= 2
        && (0..SEAT_COUNT).any(|s| is_valid_jieyin_target(state, seat, Seat(s)))
}

fn dimeng_discardable_count(state: &GameState, seat: Seat) -> usize {
    let equip_count = EquipSlot::ALL
        .iter()
        .filter(|&&slot| state.zones.equip(seat, slot).is_some())
        .count();
    state.zones.hand(seat).len() + equip_count
}

fn is_dimeng_card_eligible(state: &GameState, actor: Seat, card_id: CardId) -> bool {
    matches!(
        state.zones.zone_of(card_id),
        Zone::Hand(s) | Zone::EquipmentZone(s, _) if s == actor
    )
}

fn valid_dimeng_pair_diff(state: &GameState, actor: Seat, t1: Seat, t2: Seat) -> Option<usize> {
    if t1 == actor
        || t2 == actor
        || t1 == t2
        || !state.players[t1.index()].alive
        || !state.players[t2.index()].alive
    {
        return None;
    }
    let h1 = state.zones.hand(t1).len();
    let h2 = state.zones.hand(t2).len();
    if h1 == 0 && h2 == 0 {
        return None;
    }
    Some(h1.abs_diff(h2))
}

fn can_use_dimeng(state: &GameState, seat: Seat) -> bool {
    if !seat_has_active_skill(state, seat, SkillId::Dimeng)
        || is_phase_once_used(state, seat, SkillId::Dimeng)
    {
        return false;
    }
    let budget = dimeng_discardable_count(state, seat);
    let others = alive_seats_in_order(state, seat.next());
    for i in 0..others.len() {
        let t1 = others.as_slice()[i];
        if t1 == seat {
            continue;
        }
        for &t2 in &others.as_slice()[(i + 1)..] {
            if t2 == seat {
                continue;
            }
            if valid_dimeng_pair_diff(state, seat, t1, t2).is_some_and(|diff| diff <= budget) {
                return true;
            }
        }
    }
    false
}

fn can_use_tianyi(state: &GameState, seat: Seat) -> bool {
    seat_has_active_skill(state, seat, SkillId::Tianyi)
        && !is_phase_once_used(state, seat, SkillId::Tianyi)
        && (0..SEAT_COUNT).any(|s| can_pindian(state, seat, Seat(s)))
}

pub(crate) fn collect_active_skill_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    if can_use_jieyin(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Jieyin,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if can_use_dimeng(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Dimeng,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if can_use_tianyi(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Tianyi,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
}

pub(crate) fn validate_active_skill(
    state: &GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Option<Result<(), ActionError>> {
    match skill_id {
        SkillId::Jieyin => {
            if !seat_has_active_skill(state, actor, SkillId::Jieyin)
                || is_phase_once_used(state, actor, SkillId::Jieyin)
            {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Jieyin)));
            }
            if let Some(opt) = option {
                return Some(Err(ActionError::InvalidOptionIndex(opt)));
            }
            if cards.len() != 2 {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 2,
                    max: 2,
                    actual: cards.len() as u8,
                }));
            }
            if cards[0] == cards[1] {
                return Some(Err(ActionError::DuplicateCard(cards[0])));
            }
            for &c in cards {
                if state.zones.zone_of(c) != Zone::Hand(actor) {
                    return Some(Err(ActionError::InvalidCardSelection(format!(
                        "Jieyin requires hand cards, {c:?} is not in {actor:?}'s hand"
                    ))));
                }
            }
            if targets.len() != 1 || !is_valid_jieyin_target(state, actor, targets[0]) {
                return Some(Err(ActionError::InvalidTargetSelection(
                    "Jieyin requires 1 wounded other male target".into(),
                )));
            }
            Some(Ok(()))
        }
        SkillId::Dimeng => {
            if !seat_has_active_skill(state, actor, SkillId::Dimeng)
                || is_phase_once_used(state, actor, SkillId::Dimeng)
            {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Dimeng)));
            }
            if let Some(opt) = option {
                return Some(Err(ActionError::InvalidOptionIndex(opt)));
            }
            if targets.len() != 2 {
                return Some(Err(ActionError::InvalidTargetSelection(
                    "Dimeng requires 2 distinct other alive targets".into(),
                )));
            }
            let Some(diff) = valid_dimeng_pair_diff(state, actor, targets[0], targets[1]) else {
                return Some(Err(ActionError::InvalidTargetSelection(
                    "Dimeng targets must be 2 other alive seats with at least 1 total hand card"
                        .into(),
                )));
            };
            if cards.len() != diff {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: diff as u8,
                    max: diff as u8,
                    actual: cards.len() as u8,
                }));
            }
            let mut seen = CardMask::EMPTY;
            for &c in cards {
                if seen.contains(c) {
                    return Some(Err(ActionError::DuplicateCard(c)));
                }
                if !is_dimeng_card_eligible(state, actor, c) {
                    return Some(Err(ActionError::InvalidCardSelection(format!(
                        "Dimeng discard {c:?} is not in {actor:?}'s hand or equipment zone"
                    ))));
                }
                seen.insert(c);
            }
            Some(Ok(()))
        }
        SkillId::Tianyi => {
            if !seat_has_active_skill(state, actor, SkillId::Tianyi)
                || is_phase_once_used(state, actor, SkillId::Tianyi)
            {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Tianyi)));
            }
            if let Some(opt) = option {
                return Some(Err(ActionError::InvalidOptionIndex(opt)));
            }
            if !cards.is_empty() {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 0,
                    max: 0,
                    actual: cards.len() as u8,
                }));
            }
            if targets.len() != 1 || !can_pindian(state, actor, targets[0]) {
                return Some(Err(ActionError::InvalidTargetSelection(
                    "Tianyi requires 1 other alive target with hand cards for Pindian".into(),
                )));
            }
            Some(Ok(()))
        }
        _ => None,
    }
}

pub(crate) fn apply_active_skill<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: Vec<CardId>,
    targets: Vec<Seat>,
    _option: Option<u8>,
    sink: &mut S,
) -> bool {
    match skill_id {
        SkillId::Jieyin => {
            mark_phase_once_used(state, actor, SkillId::Jieyin);
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Jieyin,
                timing: Timing::PhasePlayStart,
            });
            // LIFO stack: push heal continuation first (runs second), then discard 2 hand cards (runs first).
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Jieyin,
                    owner: actor,
                    target: targets.first().copied(),
                    stage: 0,
                    ..SkillActionFrame::default()
                },
            );
            push_move_cards(
                state,
                &[
                    (cards[0], Zone::DiscardPile, None),
                    (cards[1], Zone::DiscardPile, None),
                ],
                MoveReason::Discard,
                Some(actor),
            );
            true
        }
        SkillId::Dimeng => {
            mark_phase_once_used(state, actor, SkillId::Dimeng);
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Dimeng,
                timing: Timing::PhasePlayStart,
            });
            // LIFO stack: push atomic swap continuation first (runs second), then optional discards (runs first).
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Dimeng,
                    owner: actor,
                    target: targets.first().copied(),
                    target2: targets.get(1).copied(),
                    stage: 0,
                    ..SkillActionFrame::default()
                },
            );
            if !cards.is_empty() {
                let mut moves: FixedVec<(CardId, Zone, Option<CardKind>), CARD_COUNT> =
                    FixedVec::new();
                for c in cards {
                    moves.push((c, Zone::DiscardPile, None));
                }
                push_move_cards(state, moves.as_slice(), MoveReason::Discard, Some(actor));
            }
            true
        }
        SkillId::Tianyi => {
            mark_phase_once_used(state, actor, SkillId::Tianyi);
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Tianyi,
                timing: Timing::PhasePlayStart,
            });
            if let Some(&target) = targets.first() {
                push_skill_action(
                    state,
                    SkillActionFrame {
                        skill_id: SkillId::Tianyi,
                        owner: actor,
                        target: Some(target),
                        stage: 0,
                        ..SkillActionFrame::default()
                    },
                );
                let _ = push_pindian(state, actor, target);
            }
            true
        }
        _ => false,
    }
}

pub(crate) fn enumerate_active_skill_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if can_use_jieyin(state, seat) {
        let hand = state.zones.hand(seat);
        let mut added = 0usize;
        'jieyin: for &target in alive_seats_in_order(state, seat.next()).iter() {
            if !is_valid_jieyin_target(state, seat, target) {
                continue;
            }
            for i in 0..hand.len() {
                for j in (i + 1)..hand.len() {
                    out.push(Action::UseActiveSkill {
                        skill_id: SkillId::Jieyin,
                        cards: vec![hand[i], hand[j]],
                        targets: vec![target],
                        option: None,
                    });
                    added += 1;
                    if added >= 16 {
                        break 'jieyin;
                    }
                }
            }
        }
    }

    if can_use_dimeng(state, seat) {
        let mut pool = Vec::with_capacity(dimeng_discardable_count(state, seat));
        pool.extend_from_slice(state.zones.hand(seat));
        for slot in EquipSlot::ALL {
            if let Some(c) = state.zones.equip(seat, slot) {
                pool.push(c);
            }
        }
        let others = alive_seats_in_order(state, seat.next());
        let mut added = 0usize;
        'dimeng: for i in 0..others.len() {
            let t1 = others.as_slice()[i];
            if t1 == seat {
                continue;
            }
            for &t2 in &others.as_slice()[(i + 1)..] {
                if t2 == seat {
                    continue;
                }
                let Some(diff) = valid_dimeng_pair_diff(state, seat, t1, t2) else {
                    continue;
                };
                if diff > pool.len() {
                    continue;
                }
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Dimeng,
                    cards: pool[..diff].to_vec(),
                    targets: vec![t1, t2],
                    option: None,
                });
                added += 1;
                if added >= 16 {
                    break 'dimeng;
                }
                if diff > 0 && pool.len() > diff {
                    out.push(Action::UseActiveSkill {
                        skill_id: SkillId::Dimeng,
                        cards: pool[(pool.len() - diff)..].to_vec(),
                        targets: vec![t1, t2],
                        option: None,
                    });
                    added += 1;
                    if added >= 16 {
                        break 'dimeng;
                    }
                }
            }
        }
    }

    if can_use_tianyi(state, seat) {
        for &target in alive_seats_in_order(state, seat.next()).iter() {
            if can_pindian(state, seat, target) {
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Tianyi,
                    cards: Vec::new(),
                    targets: vec![target],
                    option: None,
                });
            }
        }
    }
}

pub(crate) fn step_skill_action<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::SkillAction(mut frame) = top.frame else {
        return false;
    };

    match frame.skill_id {
        SkillId::Lianying => match frame.stage {
            LIANYING_STAGE_AWAIT_TARGETS => {
                let alive = alive_seats_in_order(state, frame.owner);
                let max_targets = frame.aux[0].min(alive.len() as u8);
                if !state.players[frame.owner.index()].alive || max_targets == 0 {
                    state.stack.pop();
                    return false;
                }
                state.open_decision(frame.owner);
                true
            }
            LIANYING_STAGE_DRAW_NEXT => {
                let mut cursor = usize::from(frame.aux[1]);
                while cursor < frame.targets.len() {
                    let target = frame.targets.as_slice()[cursor];
                    cursor += 1;
                    if state.players[target.index()].alive {
                        frame.aux[1] = cursor as u8;
                        if let Some(slot) = state.stack.last_mut() {
                            slot.frame = Frame::SkillAction(frame);
                        }
                        push_draw_cards(state, target, 1, sink);
                        return false;
                    }
                }
                state.stack.pop();
                false
            }
            _ => {
                state.stack.pop();
                false
            }
        },
        SkillId::Jieyin => {
            state.stack.pop();
            let owner = frame.owner;
            if state.players[owner.index()].alive
                && state.players[owner.index()].hp < state.players[owner.index()].max_hp
            {
                state.players[owner.index()].hp += 1;
                sink.emit(GameEvent::HpRecovered {
                    seat: owner,
                    amount: 1,
                });
            }
            if let Some(target) = frame.target
                && state.players[target.index()].alive
                && state.players[target.index()].hp < state.players[target.index()].max_hp
            {
                state.players[target.index()].hp += 1;
                sink.emit(GameEvent::HpRecovered {
                    seat: target,
                    amount: 1,
                });
            }
            false
        }
        SkillId::Haoshi => match frame.stage {
            HAOSHI_STAGE_DRAW => {
                let draw_count = frame.aux[0];
                frame.stage = HAOSHI_STAGE_CHECK_DISTRIBUTE;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SkillAction(frame);
                }
                push_draw_cards(state, frame.owner, draw_count, sink);
                false
            }
            HAOSHI_STAGE_CHECK_DISTRIBUTE => {
                let owner = frame.owner;
                let hand_len = state.zones.hand(owner).len();
                if !state.players[owner.index()].alive || hand_len <= 5 {
                    state.stack.pop();
                    return false;
                }
                let mut min_hand: Option<usize> = None;
                for &seat in alive_seats_in_order(state, owner.next()).iter() {
                    if seat == owner {
                        continue;
                    }
                    let len = state.zones.hand(seat).len();
                    min_hand = Some(min_hand.map_or(len, |m| m.min(len)));
                }
                let Some(min_len) = min_hand else {
                    state.stack.pop();
                    return false;
                };
                let mut eligible = FixedVec::<Seat, 8>::new();
                for &seat in alive_seats_in_order(state, owner.next()).iter() {
                    if seat != owner && state.zones.hand(seat).len() == min_len {
                        let _ = eligible.try_push(seat);
                    }
                }
                if eligible.is_empty() {
                    state.stack.pop();
                    return false;
                }
                frame.targets = eligible;
                frame.aux[0] = (hand_len / 2) as u8;
                frame.stage = HAOSHI_STAGE_AWAIT_DISTRIBUTE;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SkillAction(frame);
                }
                state.open_decision(owner);
                true
            }
            HAOSHI_STAGE_AWAIT_DISTRIBUTE => {
                if !state.players[frame.owner.index()].alive {
                    state.stack.pop();
                    return false;
                }
                state.open_decision(frame.owner);
                true
            }
            _ => {
                state.stack.pop();
                false
            }
        },
        SkillId::Dimeng => {
            state.stack.pop();
            if let (Some(t1), Some(t2)) = (frame.target, frame.target2)
                && state.players[t1.index()].alive
                && state.players[t2.index()].alive
            {
                let mut moves: FixedVec<(CardId, Zone, Option<CardKind>), CARD_COUNT> =
                    FixedVec::new();
                for &c in state.zones.hand(t1) {
                    moves.push((c, Zone::Hand(t2), None));
                }
                for &c in state.zones.hand(t2) {
                    moves.push((c, Zone::Hand(t1), None));
                }
                if !moves.is_empty() {
                    push_move_cards(state, moves.as_slice(), MoveReason::Rule, Some(frame.owner));
                }
            }
            false
        }
        _ => {
            state.stack.pop();
            false
        }
    }
}

pub(crate) fn skill_action_prompt(
    state: &GameState,
    frame: &SkillActionFrame,
) -> Option<PromptKind> {
    match frame.skill_id {
        SkillId::Lianying if frame.stage == LIANYING_STAGE_AWAIT_TARGETS => {
            let eligible_targets = alive_seats_in_order(state, frame.owner);
            let max_count = frame.aux[0].min(eligible_targets.len() as u8);
            Some(PromptKind::SelectTargets {
                min_count: 1,
                max_count,
                allow_pass: true,
                eligible_targets: eligible_targets.as_slice().to_vec(),
                reason: SelectTargetsReason::Lianying,
            })
        }
        SkillId::Haoshi if frame.stage == HAOSHI_STAGE_AWAIT_DISTRIBUTE => {
            Some(PromptKind::DistributeCards {
                cards: state
                    .zones
                    .hand(frame.owner)
                    .iter()
                    .copied()
                    .map(CardView::from_card_id)
                    .collect(),
                eligible_targets: frame.targets.as_slice().to_vec(),
                max_targets: 1,
                min_assign: frame.aux[0],
                max_assign: frame.aux[0],
            })
        }
        _ => None,
    }
}

pub(crate) fn skill_action_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    match frame.skill_id {
        SkillId::Lianying if frame.stage == LIANYING_STAGE_AWAIT_TARGETS => Some("SelectTargets"),
        SkillId::Haoshi if frame.stage == HAOSHI_STAGE_AWAIT_DISTRIBUTE => Some("DistributeCards"),
        _ => None,
    }
}

pub(crate) fn validate_skill_action(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match frame.skill_id {
        SkillId::Lianying if frame.stage == LIANYING_STAGE_AWAIT_TARGETS => match action {
            Action::Pass => Ok(()),
            Action::ConfirmTargets { targets } => {
                let alive_count = alive_seats_in_order(state, frame.owner).len();
                let max_count = usize::from(frame.aux[0]).min(alive_count);
                if targets.is_empty() || targets.len() > max_count {
                    return Err(ActionError::InvalidTargetSelection(
                        "count out of range".into(),
                    ));
                }
                for (i, &t) in targets.iter().enumerate() {
                    if targets[..i].contains(&t) || !state.players[t.index()].alive {
                        return Err(ActionError::InvalidTargetSelection(format!(
                            "invalid target {t:?}"
                        )));
                    }
                }
                Ok(())
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        SkillId::Haoshi if frame.stage == HAOSHI_STAGE_AWAIT_DISTRIBUTE => match action {
            Action::SubmitDistribution { assignments } => {
                let need = frame.aux[0];
                if assignments.len() != usize::from(need) {
                    return Err(ActionError::CardCountOutOfRange {
                        min: need,
                        max: need,
                        actual: assignments.len() as u8,
                    });
                }
                let mut seen = CardMask::EMPTY;
                let mut distinct_targets_mask: u8 = 0;
                for a in assignments {
                    if seen.contains(a.card_id) {
                        return Err(ActionError::DuplicateCard(a.card_id));
                    }
                    if state.zones.zone_of(a.card_id) != Zone::Hand(frame.owner) {
                        return Err(ActionError::InvalidCardSelection(format!(
                            "card {:?} is not in {:?}'s hand",
                            a.card_id, frame.owner
                        )));
                    }
                    seen.insert(a.card_id);
                    if !frame.targets.contains(&a.target) || !state.players[a.target.index()].alive
                    {
                        return Err(ActionError::InvalidTargetSelection(format!(
                            "{:?} is not an eligible Haoshi target",
                            a.target
                        )));
                    }
                    distinct_targets_mask |= 1u8 << a.target.0;
                }
                if distinct_targets_mask.count_ones() > 1 {
                    return Err(ActionError::InvalidTargetSelection(
                        "Haoshi must assign all cards to a single minimum-hand target".into(),
                    ));
                }
                Ok(())
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        _ => Err(ActionError::NoActivePrompt),
    }
}

pub(crate) fn apply_skill_action<S: EventSink>(
    state: &mut GameState,
    _actor: Seat,
    action: Action,
    _sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::SkillAction(mut frame) = top.frame else {
        return;
    };

    match frame.skill_id {
        SkillId::Lianying if frame.stage == LIANYING_STAGE_AWAIT_TARGETS => match action {
            Action::Pass => {
                state.stack.pop();
            }
            Action::ConfirmTargets { targets } => {
                let mut ordered = FixedVec::<Seat, 8>::new();
                for &seat in alive_seats_in_order(state, state.active_turn_seat).iter() {
                    if targets.contains(&seat) {
                        let _ = ordered.try_push(seat);
                    }
                }
                frame.targets = ordered;
                frame.stage = LIANYING_STAGE_DRAW_NEXT;
                frame.aux[1] = 0;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SkillAction(frame);
                }
            }
            _ => {
                state.stack.pop();
            }
        },
        SkillId::Haoshi if frame.stage == HAOSHI_STAGE_AWAIT_DISTRIBUTE => {
            state.stack.pop();
            if let Action::SubmitDistribution { assignments } = action {
                let mut moves: FixedVec<(CardId, Zone, Option<CardKind>), CARD_COUNT> =
                    FixedVec::new();
                for a in assignments {
                    moves.push((a.card_id, Zone::Hand(a.target), None));
                }
                if !moves.is_empty() {
                    push_move_cards(state, moves.as_slice(), MoveReason::Rule, Some(frame.owner));
                }
            }
        }
        _ => {
            state.stack.pop();
        }
    }
}

pub(crate) fn on_skill_action_return<S: EventSink>(
    state: &mut GameState,
    parent_idx: usize,
    ret: FrameReturn,
    _sink: &mut S,
) {
    let Some(Frame::SkillAction(frame)) = state.stack.as_slice().get(parent_idx).map(|e| e.frame)
    else {
        return;
    };
    if frame.skill_id == SkillId::Tianyi
        && let FrameReturn::Pindian(outcome) = ret
    {
        state.players[frame.owner.index()].tianyi_state = if outcome.initiator_won { 1 } else { 2 };
    }
}

pub(crate) fn cleanup_skill_action<S: EventSink>(
    _state: &mut GameState,
    _frame: SkillActionFrame,
    _sink: &mut S,
) {
}

pub(crate) fn is_slash_banned_this_turn(state: &GameState, seat: Seat) -> bool {
    state.players[seat.index()].tianyi_state == 2
}

pub(crate) fn slash_quota_bonus(state: &GameState, seat: Seat) -> u8 {
    u8::from(state.players[seat.index()].tianyi_state == 1)
}

pub(crate) fn slash_ignores_distance(state: &GameState, user: Seat, _play: &CardPlay) -> bool {
    state.players[user.index()].tianyi_state == 1
}

pub(crate) fn slash_extra_targets(state: &GameState, user: Seat, _play: &CardPlay) -> u8 {
    u8::from(state.players[user.index()].tianyi_state == 1)
}
