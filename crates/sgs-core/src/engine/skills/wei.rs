//! Wei faction 8 generals (15 skills):
//! - 界曹操 (`Jianxiong`, `Hujia`)
//! - 界司马懿 (`Fankui`, `Guicai`)
//! - 界郭嘉 (`Tiandu`, `Yiji`)
//! - 界张辽 (`Tuxi`)
//! - 界甄姬 (`Qingguo` [VIRTUAL_CONVERSIONS], `Luoshen`)
//! - 荀彧 (`Quhu`, `Jieming`)
//! - 曹丕 (`Xingshang`, `Fangzhu`, `Songwei`)
//! - 张郃 (`Qiaobian`)

use crate::engine::combat::push_damage;
use crate::engine::judge::{
    can_seat_retrial, has_eligible_retrial_card, push_judge, push_retrial_select,
};
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::skills::{
    find_lord_with_skill, is_phase_once_used, mark_phase_once_used, push_skill_action,
    seat_has_active_skill, subject_damage_frame, subject_death_frame, subject_judge_frame,
    subject_phase_frame, subject_phase_frame_mut,
};
use crate::engine::tricks_single::{can_pindian, push_pindian};
use crate::engine::triggers::trigger_skill_option;
use crate::engine::{ChooseZoneRequest, FrameReturn, push_choose_zone_card};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, CardView, ChooseZoneReason, JudgeCardView, PromptKind, SelectCardsReason,
    SelectTargetsReason, SkillSource, UsableSkillHint, ZoneCardPick,
};
use crate::queries::{
    ZoneFilter, alive_seats_in_order, has_delayed_trick, in_attack_range, seat_has_pickable_card,
};
use crate::skills::{SkillId, Timing};
use crate::state::{Frame, GameState, PhaseStage, RequestCardFrame, RetrialMode, SkillActionFrame};
use crate::types::{
    CARD_COUNT, CardColor, CardId, CardKind, CardMask, DamageElement, EquipSlot, FixedVec, Kingdom,
    MoveReason, Phase, SEAT_COUNT, Seat, Zone,
};

// =============================================================================
// Shared Wei Helpers
// =============================================================================

fn other_alive_seats_in_order(state: &GameState, owner: Seat) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    for &s in alive_seats_in_order(state, owner).iter() {
        if s != owner {
            out.push(s);
        }
    }
    out
}

fn other_alive_seats_with_hand(state: &GameState, owner: Seat) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    for &s in alive_seats_in_order(state, owner).iter() {
        if s != owner && !state.zones.hand(s).is_empty() {
            out.push(s);
        }
    }
    out
}

// =============================================================================
// Faction Dispatch Entry Points
// =============================================================================

pub(crate) fn collect_cross_seat_trigger_candidates(
    state: &GameState,
    seat: Seat,
    timing: Timing,
    out: &mut FixedVec<SkillId, 3>,
) {
    if timing == Timing::JudgeResolved
        && state.players[seat.index()].kingdom == Kingdom::Wei
        && let Some(lord_seat) = find_lord_with_skill(state, SkillId::Songwei)
        && lord_seat != seat
    {
        let _ = out.try_push(SkillId::Songwei);
    }
}

pub(crate) fn trigger_condition_met(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    _move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> bool {
    match (skill_id, timing) {
        (SkillId::Jianxiong, Timing::Damaged) => {
            subject_damage_frame(state, subject_frame_idx).is_some_and(|dmg| dmg.target == seat)
        }
        (SkillId::Fankui, Timing::Damaged) => subject_damage_frame(state, subject_frame_idx)
            .is_some_and(|dmg| {
                dmg.target == seat
                    && dmg.source.is_some_and(|src| {
                        src != seat
                            && state.players[src.index()].alive
                            && seat_has_pickable_card(
                                state,
                                seat,
                                src,
                                ZoneFilter::HAND_AND_EQUIP,
                                MoveReason::Obtain,
                            )
                    })
            }),
        (SkillId::Guicai, Timing::JudgeRetrial) => {
            subject_judge_frame(state, subject_frame_idx).is_some()
                && can_seat_retrial(state, seat)
                && has_eligible_retrial_card(state, seat, false, true)
        }
        (SkillId::Tiandu, Timing::JudgeResolved) => subject_judge_frame(state, subject_frame_idx)
            .is_some_and(|j| {
                j.seat == seat
                    && j.card_id
                        .is_some_and(|c| state.zones.zone_of(c) == Zone::ProcessingZone)
            }),
        (SkillId::Yiji, Timing::Damaged) => {
            subject_damage_frame(state, subject_frame_idx).is_some_and(|dmg| dmg.target == seat)
        }
        (SkillId::Tuxi, Timing::PhaseDrawCount) => subject_phase_frame(state, subject_frame_idx)
            .is_some_and(|pf| {
                pf.seat == seat
                    && pf.phase == Phase::Draw
                    && pf.draw_count > 0
                    && !other_alive_seats_with_hand(state, seat).is_empty()
            }),
        (SkillId::Luoshen, Timing::PhasePrepareStart) => {
            subject_phase_frame(state, subject_frame_idx)
                .is_some_and(|pf| pf.seat == seat && pf.phase == Phase::Prepare)
        }
        (SkillId::Jieming, Timing::Damaged) => subject_damage_frame(state, subject_frame_idx)
            .is_some_and(|dmg| {
                dmg.target == seat && !jieming_eligible_targets(state, seat).is_empty()
            }),
        (SkillId::Xingshang, Timing::BeforeDeath) => subject_death_frame(state, subject_frame_idx)
            .is_some_and(|death| {
                death.dead_seat != seat
                    && seat_has_pickable_card(
                        state,
                        seat,
                        death.dead_seat,
                        ZoneFilter::HAND_AND_EQUIP,
                        MoveReason::Obtain,
                    )
            }),
        (SkillId::Fangzhu, Timing::Damaged) => subject_damage_frame(state, subject_frame_idx)
            .is_some_and(|dmg| {
                dmg.target == seat && !other_alive_seats_in_order(state, seat).is_empty()
            }),
        (SkillId::Songwei, Timing::JudgeResolved) => subject_judge_frame(state, subject_frame_idx)
            .is_some_and(|j| {
                j.seat == seat
                    && j.result.is_some_and(|r| r.suit.color() == CardColor::Black)
                    && find_lord_with_skill(state, SkillId::Songwei)
                        .is_some_and(|lord| lord != seat)
            }),
        (
            SkillId::Qiaobian,
            Timing::PhaseJudgeStart
            | Timing::PhaseDrawStart
            | Timing::PhasePlayStart
            | Timing::PhaseDiscardStart,
        ) => qiaobian_trigger_condition_met(state, seat, timing, subject_frame_idx),
        _ => false,
    }
}

pub(crate) fn trigger_max_repeats(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    _move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> u8 {
    match (skill_id, timing) {
        (SkillId::Fankui | SkillId::Yiji | SkillId::Jieming, Timing::Damaged) => {
            subject_damage_frame(state, subject_frame_idx)
                .filter(|dmg| dmg.target == seat)
                .map_or(1, |dmg| dmg.amount.max(1))
        }
        _ => 1,
    }
}

pub(crate) fn execute_trigger_skill<S: EventSink>(
    state: &mut GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    _move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
    sink: &mut S,
) {
    match (skill_id, timing) {
        (SkillId::Jianxiong, Timing::Damaged) => {
            let mut obtain_moves: FixedVec<(CardId, Zone, Option<CardKind>), 4> = FixedVec::new();
            if let Some(dmg) = subject_damage_frame(state, subject_frame_idx)
                && let Some(cp) = dmg.from_card
            {
                for &card_id in cp.cards.iter() {
                    if state.zones.zone_of(card_id) == Zone::ProcessingZone {
                        let _ = obtain_moves.try_push((card_id, Zone::Hand(seat), None));
                    }
                }
            }
            // LIFO stack order: push draw first (runs second), then obtain moves (runs first).
            push_draw_cards(state, seat, 1, sink);
            if !obtain_moves.is_empty() {
                push_move_cards(
                    state,
                    obtain_moves.as_slice(),
                    MoveReason::Obtain,
                    Some(seat),
                );
            }
        }
        (SkillId::Fankui, Timing::Damaged) => {
            if let Some(dmg) = subject_damage_frame(state, subject_frame_idx)
                && let Some(src) = dmg.source
                && src != seat
                && state.players[src.index()].alive
                && seat_has_pickable_card(
                    state,
                    seat,
                    src,
                    ZoneFilter::HAND_AND_EQUIP,
                    MoveReason::Obtain,
                )
            {
                push_choose_zone_card(
                    state,
                    ChooseZoneRequest {
                        allow_hand: true,
                        allow_equip: true,
                        allow_judge: false,
                        reason: ChooseZoneReason::Fankui,
                        ..ChooseZoneRequest::new(seat, src, Zone::Hand(seat), MoveReason::Obtain)
                    },
                );
            }
        }
        (SkillId::Guicai, Timing::JudgeRetrial) => {
            push_retrial_select(state, seat, RetrialMode::ReplaceToDiscard, false, true);
        }
        (SkillId::Tiandu, Timing::JudgeResolved) => {
            if let Some(j) = subject_judge_frame(state, subject_frame_idx)
                && j.seat == seat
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
        (SkillId::Yiji, Timing::Damaged) => {
            // LIFO stack order: push Yiji distribution continuation first (runs second),
            // then push draw 2 cards (runs first).
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Yiji,
                    owner: seat,
                    stage: 0,
                    ..SkillActionFrame::default()
                },
            );
            push_draw_cards(state, seat, 2, sink);
        }
        (SkillId::Tuxi, Timing::PhaseDrawCount) => {
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Tuxi,
                    owner: seat,
                    stage: TUXI_SELECT_TARGETS,
                    subject_frame_idx,
                    ..SkillActionFrame::default()
                },
            );
        }
        (SkillId::Luoshen, Timing::PhasePrepareStart) => {
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Luoshen,
                    owner: seat,
                    stage: LUOSHEN_START_JUDGE,
                    ..SkillActionFrame::default()
                },
            );
        }
        (SkillId::Jieming, Timing::Damaged) => {
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Jieming,
                    owner: seat,
                    stage: 0,
                    ..SkillActionFrame::default()
                },
            );
        }
        (SkillId::Xingshang, Timing::BeforeDeath) => {
            if let Some(death) = subject_death_frame(state, subject_frame_idx)
                && death.dead_seat != seat
            {
                let dead_seat = death.dead_seat;
                let mut moves: FixedVec<(CardId, Zone, Option<CardKind>), CARD_COUNT> =
                    FixedVec::new();
                for &c in state.zones.hand(dead_seat) {
                    let _ = moves.try_push((c, Zone::Hand(seat), None));
                }
                for slot in EquipSlot::ALL {
                    if let Some(c) = state.zones.equip(dead_seat, slot) {
                        let _ = moves.try_push((c, Zone::Hand(seat), None));
                    }
                }
                if !moves.is_empty() {
                    push_move_cards(state, moves.as_slice(), MoveReason::Obtain, Some(seat));
                }
            }
        }
        (SkillId::Fangzhu, Timing::Damaged) => {
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Fangzhu,
                    owner: seat,
                    stage: 0,
                    ..SkillActionFrame::default()
                },
            );
        }
        (SkillId::Songwei, Timing::JudgeResolved) => {
            if let Some(lord) = find_lord_with_skill(state, SkillId::Songwei)
                && lord != seat
            {
                push_draw_cards(state, lord, 1, sink);
            }
        }
        (
            SkillId::Qiaobian,
            Timing::PhaseJudgeStart
            | Timing::PhaseDrawStart
            | Timing::PhasePlayStart
            | Timing::PhaseDiscardStart,
        ) => qiaobian_execute_trigger(state, seat, subject_frame_idx),
        _ => {}
    }
}

pub(crate) fn lord_chain_skill_for_request(
    state: &GameState,
    frame: &RequestCardFrame,
) -> Option<(SkillId, Kingdom)> {
    let lord = frame.responder;
    if !seat_has_active_skill(state, lord, SkillId::Hujia) {
        return None;
    }
    let has_wei_ally = (0..SEAT_COUNT).any(|s| {
        let seat = Seat(s);
        seat != lord
            && state.players[seat.index()].alive
            && state.players[seat.index()].kingdom == Kingdom::Wei
    });
    has_wei_ally.then_some((SkillId::Hujia, Kingdom::Wei))
}

pub(crate) fn collect_active_skill_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    quhu_collect_hint(state, seat, hints);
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
        SkillId::Quhu => Some(quhu_validate_active(state, actor, cards, targets, option)),
        _ => None,
    }
}

pub(crate) fn apply_active_skill<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    skill_id: SkillId,
    _cards: &[CardId],
    targets: &[Seat],
    _option: Option<u8>,
    sink: &mut S,
) -> bool {
    match skill_id {
        SkillId::Quhu => quhu_apply_active(state, actor, targets, sink),
        _ => false,
    }
}

pub(crate) fn enumerate_active_skill_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    quhu_enumerate_actions(state, seat, out);
}

pub(crate) fn step_skill_action<S: EventSink>(state: &mut GameState, _sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::SkillAction(frame) = top.frame else {
        return false;
    };
    match frame.skill_id {
        SkillId::Yiji => yiji_step(state, frame),
        SkillId::Tuxi => tuxi_step(state, frame),
        SkillId::Luoshen => luoshen_step(state, frame),
        SkillId::Quhu => quhu_step(state, frame),
        SkillId::Jieming => jieming_step(state, frame),
        SkillId::Fangzhu => fangzhu_step(state, frame),
        SkillId::Qiaobian => qiaobian_step(state, frame),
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
        SkillId::Yiji => yiji_prompt(state, frame),
        SkillId::Tuxi => tuxi_prompt(state, frame),
        SkillId::Luoshen => luoshen_prompt(frame),
        SkillId::Quhu => quhu_prompt(state, frame),
        SkillId::Jieming => jieming_prompt(state, frame),
        SkillId::Fangzhu => fangzhu_prompt(state, frame),
        SkillId::Qiaobian => qiaobian_prompt(state, frame),
        _ => None,
    }
}

pub(crate) fn skill_action_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    match frame.skill_id {
        SkillId::Yiji => Some("DistributeCards"),
        SkillId::Tuxi => tuxi_prompt_label(frame),
        SkillId::Luoshen => luoshen_prompt_label(frame),
        SkillId::Quhu => quhu_prompt_label(frame),
        SkillId::Jieming | SkillId::Fangzhu => Some("SelectTargets"),
        SkillId::Qiaobian => qiaobian_prompt_label(frame),
        _ => None,
    }
}

pub(crate) fn validate_skill_action(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match frame.skill_id {
        SkillId::Yiji => yiji_validate(state, frame, action),
        SkillId::Tuxi => tuxi_validate(state, frame, action),
        SkillId::Luoshen => luoshen_validate(frame, action),
        SkillId::Quhu => quhu_validate(state, frame, action),
        SkillId::Jieming => jieming_validate(state, action),
        SkillId::Fangzhu => fangzhu_validate(state, frame, action),
        SkillId::Qiaobian => qiaobian_validate(state, frame, action),
        _ => Err(ActionError::NoActivePrompt),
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
    match frame.skill_id {
        SkillId::Yiji => yiji_apply(state, actor, action),
        SkillId::Tuxi => tuxi_apply(state, frame, action),
        SkillId::Luoshen => luoshen_apply(state, actor, frame, action, sink),
        SkillId::Quhu => quhu_apply(state, frame, action),
        SkillId::Jieming => jieming_apply(state, action, sink),
        SkillId::Fangzhu => fangzhu_apply(state, frame, action, sink),
        SkillId::Qiaobian => qiaobian_apply(state, actor, frame, action, sink),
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
    match frame.skill_id {
        SkillId::Luoshen => luoshen_on_return(state, parent_idx, frame, ret),
        SkillId::Quhu => quhu_on_return(state, parent_idx, frame, ret),
        _ => {}
    }
}

// =============================================================================
// 界郭嘉: 【遗计】(`Yiji`)
// =============================================================================

fn yiji_step(state: &mut GameState, frame: SkillActionFrame) -> bool {
    if !state.players[frame.owner.index()].alive
        || state.zones.hand(frame.owner).is_empty()
        || other_alive_seats_in_order(state, frame.owner).is_empty()
    {
        state.stack.pop();
        return false;
    }
    state.open_decision(frame.owner);
    true
}

fn yiji_prompt(state: &GameState, frame: &SkillActionFrame) -> Option<PromptKind> {
    let hand = state.zones.hand(frame.owner);
    let cards: Vec<CardView> = hand.iter().copied().map(CardView::from_card_id).collect();
    let eligible_targets = other_alive_seats_in_order(state, frame.owner)
        .as_slice()
        .to_vec();
    let max_assign = 2u8.min(hand.len() as u8);
    Some(PromptKind::DistributeCards {
        cards,
        eligible_targets,
        max_targets: 2,
        min_assign: 0,
        max_assign,
    })
}

fn yiji_validate(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match action {
        Action::SubmitDistribution { assignments } => {
            let max_assign = 2u8.min(state.zones.hand(frame.owner).len() as u8);
            if assignments.len() > usize::from(max_assign) {
                return Err(ActionError::CardCountOutOfRange {
                    min: 0,
                    max: max_assign,
                    actual: assignments.len() as u8,
                });
            }
            let mut seen_cards = CardMask::EMPTY;
            let mut distinct_targets_mask: u8 = 0;
            for assignment in assignments {
                if seen_cards.contains(assignment.card_id) {
                    return Err(ActionError::DuplicateCard(assignment.card_id));
                }
                if state.zones.zone_of(assignment.card_id) != Zone::Hand(frame.owner) {
                    return Err(ActionError::InvalidCardSelection(format!(
                        "card {:?} is not in {:?}'s hand",
                        assignment.card_id, frame.owner
                    )));
                }
                seen_cards.insert(assignment.card_id);
                if assignment.target == frame.owner
                    || !state.players[assignment.target.index()].alive
                {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "{:?} is not an eligible alive distribution target",
                        assignment.target
                    )));
                }
                distinct_targets_mask |= 1u8 << assignment.target.0;
            }
            if distinct_targets_mask.count_ones() > 2 {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "assigned to {} distinct targets, max allowed is 2",
                    distinct_targets_mask.count_ones()
                )));
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn yiji_apply(state: &mut GameState, actor: Seat, action: Action) {
    state.stack.pop();
    if let Action::SubmitDistribution { assignments } = action
        && !assignments.is_empty()
    {
        let mut moves: FixedVec<(CardId, Zone, Option<CardKind>), 4> = FixedVec::new();
        for assignment in assignments {
            let _ = moves.try_push((assignment.card_id, Zone::Hand(assignment.target), None));
        }
        push_move_cards(state, moves.as_slice(), MoveReason::Rule, Some(actor));
    }
}

// =============================================================================
// 界张辽: 【突袭】(`Tuxi`)
// =============================================================================

const TUXI_SELECT_TARGETS: u8 = 0;
const TUXI_PICK_LOOP: u8 = 1;

fn tuxi_max_targets(state: &GameState, frame: &SkillActionFrame) -> u8 {
    let draw_count =
        subject_phase_frame(state, frame.subject_frame_idx).map_or(0, |pf| pf.draw_count);
    let eligible_len = other_alive_seats_with_hand(state, frame.owner).len() as u8;
    draw_count.min(eligible_len)
}

fn tuxi_step(state: &mut GameState, mut frame: SkillActionFrame) -> bool {
    if !state.players[frame.owner.index()].alive {
        state.stack.pop();
        return false;
    }
    match frame.stage {
        TUXI_SELECT_TARGETS => {
            if tuxi_max_targets(state, &frame) == 0 {
                state.stack.pop();
                return false;
            }
            state.open_decision(frame.owner);
            true
        }
        TUXI_PICK_LOOP => {
            while let Some(&target) = frame.targets.get(usize::from(frame.aux[0])) {
                frame.aux[0] = frame.aux[0].saturating_add(1);
                if state.players[target.index()].alive && !state.zones.hand(target).is_empty() {
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SkillAction(frame);
                    }
                    push_choose_zone_card(
                        state,
                        ChooseZoneRequest {
                            allow_hand: true,
                            allow_equip: false,
                            allow_judge: false,
                            reason: ChooseZoneReason::Tuxi,
                            ..ChooseZoneRequest::new(
                                frame.owner,
                                target,
                                Zone::Hand(frame.owner),
                                MoveReason::Obtain,
                            )
                        },
                    );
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
    }
}

fn tuxi_prompt(state: &GameState, frame: &SkillActionFrame) -> Option<PromptKind> {
    if frame.stage != TUXI_SELECT_TARGETS {
        return None;
    }
    let eligible = other_alive_seats_with_hand(state, frame.owner);
    let max_count = tuxi_max_targets(state, frame);
    Some(PromptKind::SelectTargets {
        min_count: 1,
        max_count,
        allow_pass: false,
        eligible_targets: eligible.as_slice().to_vec(),
        reason: SelectTargetsReason::Tuxi,
    })
}

fn tuxi_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    (frame.stage == TUXI_SELECT_TARGETS).then_some("SelectTargets")
}

fn tuxi_validate(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    if frame.stage != TUXI_SELECT_TARGETS {
        return Err(ActionError::NoActivePrompt);
    }
    match action {
        Action::ConfirmTargets { targets } => {
            let max_count = tuxi_max_targets(state, frame);
            if targets.is_empty() || targets.len() > usize::from(max_count) {
                return Err(ActionError::InvalidTargetSelection(
                    "tuxi target count out of range".into(),
                ));
            }
            for (i, &t) in targets.iter().enumerate() {
                if targets[..i].contains(&t)
                    || t == frame.owner
                    || !state.players[t.index()].alive
                    || state.zones.hand(t).is_empty()
                {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "invalid tuxi target {t:?}"
                    )));
                }
            }
            Ok(())
        }
        Action::Pass => Err(ActionError::PassNotAllowed),
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn tuxi_apply(state: &mut GameState, mut frame: SkillActionFrame, action: Action) {
    match (frame.stage, action) {
        (TUXI_SELECT_TARGETS, Action::ConfirmTargets { targets }) => {
            let reduce = targets.len() as u8;
            if let Some(pf) = subject_phase_frame_mut(state, frame.subject_frame_idx) {
                pf.draw_count = pf.draw_count.saturating_sub(reduce);
            }
            frame.targets.clear();
            for &t in &targets {
                let _ = frame.targets.try_push(t);
            }
            frame.aux[0] = 0;
            frame.stage = TUXI_PICK_LOOP;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SkillAction(frame);
            }
        }
        _ => {
            state.stack.pop();
        }
    }
}

// =============================================================================
// 界甄姬: 【洛神】(`Luoshen`)
// =============================================================================

const LUOSHEN_START_JUDGE: u8 = 0;
const LUOSHEN_AWAIT_JUDGE: u8 = 1;
const LUOSHEN_ASK_CONTINUE: u8 = 2;
const LUOSHEN_DONE: u8 = 3;

fn luoshen_step(state: &mut GameState, mut frame: SkillActionFrame) -> bool {
    if !state.players[frame.owner.index()].alive {
        state.stack.pop();
        return false;
    }
    match frame.stage {
        LUOSHEN_START_JUDGE => {
            frame.stage = LUOSHEN_AWAIT_JUDGE;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SkillAction(frame);
            }
            push_judge(state, frame.owner);
            false
        }
        LUOSHEN_ASK_CONTINUE => {
            if !seat_has_active_skill(state, frame.owner, SkillId::Luoshen) {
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
    }
}

fn luoshen_prompt(frame: &SkillActionFrame) -> Option<PromptKind> {
    (frame.stage == LUOSHEN_ASK_CONTINUE).then(|| PromptKind::ChooseTriggerSkill {
        timing: Timing::PhasePrepareStart,
        options: vec![trigger_skill_option(SkillId::Luoshen)],
    })
}

fn luoshen_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    (frame.stage == LUOSHEN_ASK_CONTINUE).then_some("ChooseTriggerSkill")
}

fn luoshen_validate(frame: &SkillActionFrame, action: &Action) -> Result<(), ActionError> {
    if frame.stage != LUOSHEN_ASK_CONTINUE {
        return Err(ActionError::NoActivePrompt);
    }
    match action {
        Action::Pass => Ok(()),
        Action::TriggerSkill { skill_id } if *skill_id == SkillId::Luoshen => Ok(()),
        Action::TriggerSkill { skill_id } => Err(ActionError::InvalidSkillChoice(*skill_id)),
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn luoshen_apply<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    mut frame: SkillActionFrame,
    action: Action,
    sink: &mut S,
) {
    match (frame.stage, action) {
        (
            LUOSHEN_ASK_CONTINUE,
            Action::TriggerSkill {
                skill_id: SkillId::Luoshen,
            },
        ) => {
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Luoshen,
                timing: Timing::PhasePrepareStart,
            });
            frame.stage = LUOSHEN_START_JUDGE;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SkillAction(frame);
            }
        }
        _ => {
            state.stack.pop();
        }
    }
}

fn luoshen_on_return(
    state: &mut GameState,
    parent_idx: usize,
    mut frame: SkillActionFrame,
    ret: FrameReturn,
) {
    if frame.stage == LUOSHEN_AWAIT_JUDGE
        && let FrameReturn::Judge(opt_res) = ret
    {
        if let Some(res) = opt_res
            && res.suit.color() == CardColor::Black
            && state.players[frame.owner.index()].alive
        {
            let owner = frame.owner;
            frame.stage = LUOSHEN_ASK_CONTINUE;
            state.stack.as_mut_slice()[parent_idx].frame = Frame::SkillAction(frame);
            if state.zones.zone_of(res.card_id) == Zone::ProcessingZone {
                state.players[owner.index()]
                    .exempt_from_hand_limit
                    .insert(res.card_id);
                push_move_cards(
                    state,
                    &[(res.card_id, Zone::Hand(owner), None)],
                    MoveReason::Obtain,
                    Some(owner),
                );
            }
        } else {
            frame.stage = LUOSHEN_DONE;
            state.stack.as_mut_slice()[parent_idx].frame = Frame::SkillAction(frame);
        }
    }
}

// =============================================================================
// 荀彧: 【驱虎】(`Quhu`)
// =============================================================================

const QUHU_AWAIT_PINDIAN: u8 = 0;
const QUHU_RESOLVE: u8 = 1;
const QUHU_SELECT_VICTIM: u8 = 2;

fn quhu_eligible_targets(state: &GameState, actor: Seat) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    let actor_hp = state.players[actor.index()].hp;
    for &s in alive_seats_in_order(state, actor).iter() {
        if s != actor && state.players[s.index()].hp > actor_hp && can_pindian(state, actor, s) {
            out.push(s);
        }
    }
    out
}

fn quhu_damage_victims(state: &GameState, pindian_target: Seat) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    for &v in alive_seats_in_order(state, pindian_target).iter() {
        if v != pindian_target && in_attack_range(state, pindian_target, v) {
            out.push(v);
        }
    }
    out
}

fn quhu_collect_hint(state: &GameState, seat: Seat, hints: &mut Vec<UsableSkillHint>) {
    if seat_has_active_skill(state, seat, SkillId::Quhu)
        && !is_phase_once_used(state, seat, SkillId::Quhu)
        && !quhu_eligible_targets(state, seat).is_empty()
    {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Quhu,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
}

fn quhu_validate_active(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Result<(), ActionError> {
    if !seat_has_active_skill(state, actor, SkillId::Quhu)
        || is_phase_once_used(state, actor, SkillId::Quhu)
    {
        return Err(ActionError::InvalidSkillChoice(SkillId::Quhu));
    }
    if option.is_some() {
        return Err(ActionError::InvalidSkillChoice(SkillId::Quhu));
    }
    if !cards.is_empty() {
        return Err(ActionError::CardCountOutOfRange {
            min: 0,
            max: 0,
            actual: cards.len() as u8,
        });
    }
    if targets.len() != 1 {
        return Err(ActionError::InvalidTargetSelection(
            "Quhu requires exactly 1 target".into(),
        ));
    }
    let target = targets[0];
    if target == actor
        || !state.players[target.index()].alive
        || state.players[target.index()].hp <= state.players[actor.index()].hp
        || !can_pindian(state, actor, target)
    {
        return Err(ActionError::InvalidTargetSelection(format!(
            "{target:?} is not an eligible Quhu target for {actor:?}"
        )));
    }
    Ok(())
}

fn quhu_apply_active<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    targets: &[Seat],
    sink: &mut S,
) -> bool {
    let Some(&target) = targets.first() else {
        return false;
    };
    mark_phase_once_used(state, actor, SkillId::Quhu);
    sink.emit(GameEvent::SkillTriggered {
        seat: actor,
        skill_id: SkillId::Quhu,
        timing: Timing::PhasePlayStart,
    });
    // LIFO: push Quhu continuation first (runs after Pindian completes), then push Pindian on top.
    push_skill_action(
        state,
        SkillActionFrame {
            skill_id: SkillId::Quhu,
            owner: actor,
            target: Some(target),
            stage: QUHU_AWAIT_PINDIAN,
            ..SkillActionFrame::default()
        },
    );
    push_pindian(state, actor, target);
    true
}

fn quhu_enumerate_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if !seat_has_active_skill(state, seat, SkillId::Quhu)
        || is_phase_once_used(state, seat, SkillId::Quhu)
    {
        return;
    }
    for &t in quhu_eligible_targets(state, seat).iter() {
        out.push(Action::UseActiveSkill {
            skill_id: SkillId::Quhu,
            cards: Vec::new(),
            targets: vec![t],
            option: None,
        });
    }
}

fn quhu_step(state: &mut GameState, mut frame: SkillActionFrame) -> bool {
    let Some(pindian_target) = frame.target else {
        state.stack.pop();
        return false;
    };
    if !state.players[frame.owner.index()].alive || !state.players[pindian_target.index()].alive {
        state.stack.pop();
        return false;
    }
    match frame.stage {
        QUHU_RESOLVE => {
            if frame.aux[0] != 0 {
                // Initiator won Pindian -> choose victim in pindian_target's attack range (if any).
                if quhu_damage_victims(state, pindian_target).is_empty() {
                    state.stack.pop();
                    return false;
                }
                frame.stage = QUHU_SELECT_VICTIM;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SkillAction(frame);
                }
                state.open_decision(frame.owner);
                true
            } else {
                // Initiator lost or tied -> pindian_target deals 1 normal Damage to owner.
                state.stack.pop();
                push_damage(
                    state,
                    Some(pindian_target),
                    frame.owner,
                    1,
                    DamageElement::Normal,
                    false,
                    None,
                );
                false
            }
        }
        QUHU_SELECT_VICTIM => {
            if quhu_damage_victims(state, pindian_target).is_empty() {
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
    }
}

fn quhu_prompt(state: &GameState, frame: &SkillActionFrame) -> Option<PromptKind> {
    if frame.stage != QUHU_SELECT_VICTIM {
        return None;
    }
    let pindian_target = frame.target?;
    let eligible = quhu_damage_victims(state, pindian_target);
    Some(PromptKind::SelectTargets {
        min_count: 1,
        max_count: 1,
        allow_pass: false,
        eligible_targets: eligible.as_slice().to_vec(),
        reason: SelectTargetsReason::QuhuDamage,
    })
}

fn quhu_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    (frame.stage == QUHU_SELECT_VICTIM).then_some("SelectTargets")
}

fn quhu_validate(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    if frame.stage != QUHU_SELECT_VICTIM {
        return Err(ActionError::NoActivePrompt);
    }
    match action {
        Action::ConfirmTargets { targets } => {
            if targets.len() != 1 {
                return Err(ActionError::InvalidTargetSelection(
                    "Quhu victim requires exactly 1 target".into(),
                ));
            }
            let Some(pindian_target) = frame.target else {
                return Err(ActionError::NoActivePrompt);
            };
            let victim = targets[0];
            if victim == pindian_target
                || !state.players[victim.index()].alive
                || !in_attack_range(state, pindian_target, victim)
            {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{victim:?} is not in {pindian_target:?}'s attack range"
                )));
            }
            Ok(())
        }
        Action::Pass => Err(ActionError::PassNotAllowed),
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn quhu_apply(state: &mut GameState, frame: SkillActionFrame, action: Action) {
    state.stack.pop();
    if frame.stage == QUHU_SELECT_VICTIM
        && let Action::ConfirmTargets { targets } = action
        && let Some(&victim) = targets.first()
        && let Some(pindian_target) = frame.target
    {
        push_damage(
            state,
            Some(pindian_target),
            victim,
            1,
            DamageElement::Normal,
            false,
            None,
        );
    }
}

fn quhu_on_return(
    state: &mut GameState,
    parent_idx: usize,
    mut frame: SkillActionFrame,
    ret: FrameReturn,
) {
    if frame.stage == QUHU_AWAIT_PINDIAN
        && let FrameReturn::Pindian(outcome) = ret
    {
        frame.aux[0] = u8::from(outcome.initiator_won);
        frame.stage = QUHU_RESOLVE;
        state.stack.as_mut_slice()[parent_idx].frame = Frame::SkillAction(frame);
    }
}

// =============================================================================
// 荀彧: 【节命】(`Jieming`)
// =============================================================================

fn jieming_target_cap(state: &GameState, seat: Seat) -> usize {
    state.players[seat.index()].max_hp.clamp(0, 5) as usize
}

fn jieming_eligible_targets(state: &GameState, origin: Seat) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    for &s in alive_seats_in_order(state, origin).iter() {
        if state.zones.hand(s).len() < jieming_target_cap(state, s) {
            out.push(s);
        }
    }
    out
}

fn jieming_step(state: &mut GameState, frame: SkillActionFrame) -> bool {
    if !state.players[frame.owner.index()].alive
        || jieming_eligible_targets(state, frame.owner).is_empty()
    {
        state.stack.pop();
        return false;
    }
    state.open_decision(frame.owner);
    true
}

fn jieming_prompt(state: &GameState, frame: &SkillActionFrame) -> Option<PromptKind> {
    let eligible = jieming_eligible_targets(state, frame.owner);
    Some(PromptKind::SelectTargets {
        min_count: 1,
        max_count: 1,
        allow_pass: false,
        eligible_targets: eligible.as_slice().to_vec(),
        reason: SelectTargetsReason::Jieming,
    })
}

fn jieming_validate(state: &GameState, action: &Action) -> Result<(), ActionError> {
    match action {
        Action::ConfirmTargets { targets } => {
            if targets.len() != 1 {
                return Err(ActionError::InvalidTargetSelection(
                    "Jieming requires exactly 1 target".into(),
                ));
            }
            let target = targets[0];
            if !state.players[target.index()].alive
                || state.zones.hand(target).len() >= jieming_target_cap(state, target)
            {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{target:?} is not eligible for Jieming"
                )));
            }
            Ok(())
        }
        Action::Pass => Err(ActionError::PassNotAllowed),
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn jieming_apply<S: EventSink>(state: &mut GameState, action: Action, sink: &mut S) {
    state.stack.pop();
    if let Action::ConfirmTargets { targets } = action
        && let Some(&target) = targets.first()
    {
        let cap = jieming_target_cap(state, target);
        let cur = state.zones.hand(target).len();
        if cur < cap {
            push_draw_cards(state, target, (cap - cur) as u8, sink);
        }
    }
}

// =============================================================================
// 曹丕: 【放逐】(`Fangzhu`)
// =============================================================================

fn fangzhu_step(state: &mut GameState, frame: SkillActionFrame) -> bool {
    if !state.players[frame.owner.index()].alive
        || other_alive_seats_in_order(state, frame.owner).is_empty()
    {
        state.stack.pop();
        return false;
    }
    state.open_decision(frame.owner);
    true
}

fn fangzhu_prompt(state: &GameState, frame: &SkillActionFrame) -> Option<PromptKind> {
    let eligible = other_alive_seats_in_order(state, frame.owner);
    Some(PromptKind::SelectTargets {
        min_count: 1,
        max_count: 1,
        allow_pass: false,
        eligible_targets: eligible.as_slice().to_vec(),
        reason: SelectTargetsReason::Fangzhu,
    })
}

fn fangzhu_validate(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match action {
        Action::ConfirmTargets { targets } => {
            if targets.len() != 1 {
                return Err(ActionError::InvalidTargetSelection(
                    "Fangzhu requires exactly 1 target".into(),
                ));
            }
            let target = targets[0];
            if target == frame.owner || !state.players[target.index()].alive {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{target:?} is not eligible for Fangzhu"
                )));
            }
            Ok(())
        }
        Action::Pass => Err(ActionError::PassNotAllowed),
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn fangzhu_apply<S: EventSink>(
    state: &mut GameState,
    frame: SkillActionFrame,
    action: Action,
    sink: &mut S,
) {
    state.stack.pop();
    if let Action::ConfirmTargets { targets } = action
        && let Some(&target) = targets.first()
    {
        let new_turned = !state.players[target.index()].turned_over;
        state.players[target.index()].turned_over = new_turned;
        sink.emit(GameEvent::PlayerTurnedOverChanged {
            seat: target,
            turned_over: new_turned,
        });
        let owner_player = &state.players[frame.owner.index()];
        let lost_hp = (owner_player.max_hp - owner_player.hp).max(0) as u8;
        if lost_hp > 0 {
            push_draw_cards(state, target, lost_hp, sink);
        }
    }
}

// =============================================================================
// 张郃: 【巧变】(`Qiaobian`) — Contiguous 6-Stage Continuation
// =============================================================================

const QIAOBIAN_SELECT_DISCARD: u8 = 0;
const QIAOBIAN_DRAW_SELECT_TARGETS: u8 = 1;
const QIAOBIAN_DRAW_PICK_LOOP: u8 = 2;
const QIAOBIAN_MOVE_SELECT_SOURCE: u8 = 3;
const QIAOBIAN_MOVE_PICK_CARD: u8 = 4;
const QIAOBIAN_MOVE_SELECT_DEST: u8 = 5;

const QIAOBIAN_PHASE_JUDGE: u8 = 0;
const QIAOBIAN_PHASE_DRAW: u8 = 1;
const QIAOBIAN_PHASE_PLAY: u8 = 2;
const QIAOBIAN_PHASE_DISCARD: u8 = 3;

const QIAOBIAN_KIND_EQUIP: u8 = 0;
const QIAOBIAN_KIND_JUDGE: u8 = 1;

fn qiaobian_phase_code(phase: Phase) -> Option<u8> {
    match phase {
        Phase::Judge => Some(QIAOBIAN_PHASE_JUDGE),
        Phase::Draw => Some(QIAOBIAN_PHASE_DRAW),
        Phase::Play => Some(QIAOBIAN_PHASE_PLAY),
        Phase::Discard => Some(QIAOBIAN_PHASE_DISCARD),
        _ => None,
    }
}

fn qiaobian_code_to_phase(code: u8) -> Option<Phase> {
    match code {
        QIAOBIAN_PHASE_JUDGE => Some(Phase::Judge),
        QIAOBIAN_PHASE_DRAW => Some(Phase::Draw),
        QIAOBIAN_PHASE_PLAY => Some(Phase::Play),
        QIAOBIAN_PHASE_DISCARD => Some(Phase::Discard),
        _ => None,
    }
}

fn delayed_trick_code(kind: CardKind) -> u8 {
    match kind {
        CardKind::Indulgence => 1,
        CardKind::SupplyShortage => 2,
        CardKind::Lightning => 3,
        _ => 0,
    }
}

fn code_to_delayed_trick(code: u8) -> Option<CardKind> {
    match code {
        1 => Some(CardKind::Indulgence),
        2 => Some(CardKind::SupplyShortage),
        3 => Some(CardKind::Lightning),
        _ => None,
    }
}

fn code_to_equip_slot(code: u8) -> Option<EquipSlot> {
    EquipSlot::ALL.get(usize::from(code)).copied()
}

fn qiaobian_equip_dests(state: &GameState, src: Seat, slot: EquipSlot) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    for &dst in alive_seats_in_order(state, src).iter() {
        if dst != src && state.zones.equip(dst, slot).is_none() {
            out.push(dst);
        }
    }
    out
}

fn qiaobian_judge_dests(state: &GameState, src: Seat, kind: CardKind) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    for &dst in alive_seats_in_order(state, src).iter() {
        if dst != src && !has_delayed_trick(state, dst, kind) {
            out.push(dst);
        }
    }
    out
}

fn qiaobian_equip_slot_movable(state: &GameState, src: Seat, slot: EquipSlot) -> bool {
    state.zones.equip(src, slot).is_some() && !qiaobian_equip_dests(state, src, slot).is_empty()
}

fn qiaobian_judge_card_movable(state: &GameState, src: Seat, virtual_as: CardKind) -> bool {
    !qiaobian_judge_dests(state, src, virtual_as).is_empty()
}

fn qiaobian_movable_judge_card(
    state: &GameState,
    src: Seat,
    prompt_index: u8,
) -> Option<crate::types::JudgeCard> {
    state
        .zones
        .judge_zone(src)
        .iter()
        .copied()
        .filter(|jc| qiaobian_judge_card_movable(state, src, jc.virtual_as))
        .nth(usize::from(prompt_index))
}

fn qiaobian_movable_sources(state: &GameState, origin: Seat) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    for &src in alive_seats_in_order(state, origin).iter() {
        let has_equip = EquipSlot::ALL
            .iter()
            .any(|&slot| qiaobian_equip_slot_movable(state, src, slot));
        let has_judge = state
            .zones
            .judge_zone(src)
            .iter()
            .any(|jc| qiaobian_judge_card_movable(state, src, jc.virtual_as));
        if has_equip || has_judge {
            out.push(src);
        }
    }
    out
}

fn qiaobian_dests_for_frame(state: &GameState, frame: &SkillActionFrame) -> FixedVec<Seat, 8> {
    let Some(src) = frame.target else {
        return FixedVec::new();
    };
    let Some(card_id) = frame.card else {
        return FixedVec::new();
    };
    match frame.aux[0] {
        QIAOBIAN_KIND_EQUIP => {
            let Some(slot) = code_to_equip_slot(frame.aux[1]) else {
                return FixedVec::new();
            };
            if state.zones.equip(src, slot) != Some(card_id) {
                return FixedVec::new();
            }
            qiaobian_equip_dests(state, src, slot)
        }
        QIAOBIAN_KIND_JUDGE => {
            let Some(kind) = code_to_delayed_trick(frame.aux[1]) else {
                return FixedVec::new();
            };
            if !state
                .zones
                .judge_zone(src)
                .iter()
                .any(|jc| jc.card_id == card_id && jc.virtual_as == kind)
            {
                return FixedVec::new();
            }
            qiaobian_judge_dests(state, src, kind)
        }
        _ => FixedVec::new(),
    }
}

fn qiaobian_trigger_condition_met(
    state: &GameState,
    seat: Seat,
    timing: Timing,
    subject_frame_idx: Option<u8>,
) -> bool {
    subject_phase_frame(state, subject_frame_idx).is_some_and(|pf| {
        let phase_matches = matches!(
            (timing, pf.phase),
            (Timing::PhaseJudgeStart, Phase::Judge)
                | (Timing::PhaseDrawStart, Phase::Draw)
                | (Timing::PhasePlayStart, Phase::Play)
                | (Timing::PhaseDiscardStart, Phase::Discard)
        );
        if pf.seat != seat || !phase_matches || state.zones.hand(seat).is_empty() {
            return false;
        }
        if pf.phase == Phase::Draw && other_alive_seats_with_hand(state, seat).is_empty() {
            return false;
        }
        true
    })
}

fn qiaobian_execute_trigger(state: &mut GameState, seat: Seat, subject_frame_idx: Option<u8>) {
    if let Some(pf) = subject_phase_frame(state, subject_frame_idx)
        && let Some(phase_code) = qiaobian_phase_code(pf.phase)
    {
        let mut aux = [0u8; 4];
        aux[3] = phase_code;
        push_skill_action(
            state,
            SkillActionFrame {
                skill_id: SkillId::Qiaobian,
                owner: seat,
                stage: QIAOBIAN_SELECT_DISCARD,
                subject_frame_idx,
                aux,
                ..SkillActionFrame::default()
            },
        );
    }
}

fn qiaobian_step(state: &mut GameState, mut frame: SkillActionFrame) -> bool {
    if !state.players[frame.owner.index()].alive {
        state.stack.pop();
        return false;
    }
    match frame.stage {
        QIAOBIAN_SELECT_DISCARD => {
            if state.zones.hand(frame.owner).is_empty() {
                state.stack.pop();
                return false;
            }
            state.open_decision(frame.owner);
            true
        }
        QIAOBIAN_DRAW_SELECT_TARGETS => {
            if other_alive_seats_with_hand(state, frame.owner).is_empty() {
                state.stack.pop();
                return false;
            }
            state.open_decision(frame.owner);
            true
        }
        QIAOBIAN_DRAW_PICK_LOOP => {
            while let Some(&target) = frame.targets.get(usize::from(frame.aux[0])) {
                frame.aux[0] = frame.aux[0].saturating_add(1);
                if state.players[target.index()].alive && !state.zones.hand(target).is_empty() {
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SkillAction(frame);
                    }
                    push_choose_zone_card(
                        state,
                        ChooseZoneRequest {
                            allow_hand: true,
                            allow_equip: false,
                            allow_judge: false,
                            reason: ChooseZoneReason::QiaobianDraw,
                            ..ChooseZoneRequest::new(
                                frame.owner,
                                target,
                                Zone::Hand(frame.owner),
                                MoveReason::Obtain,
                            )
                        },
                    );
                    return false;
                }
            }
            state.stack.pop();
            false
        }
        QIAOBIAN_MOVE_SELECT_SOURCE => {
            if qiaobian_movable_sources(state, frame.owner).is_empty() {
                state.stack.pop();
                return false;
            }
            state.open_decision(frame.owner);
            true
        }
        QIAOBIAN_MOVE_PICK_CARD => {
            let Some(src) = frame.target else {
                state.stack.pop();
                return false;
            };
            let has_equip = EquipSlot::ALL
                .iter()
                .any(|&slot| qiaobian_equip_slot_movable(state, src, slot));
            let has_judge = state
                .zones
                .judge_zone(src)
                .iter()
                .any(|jc| qiaobian_judge_card_movable(state, src, jc.virtual_as));
            if !state.players[src.index()].alive || (!has_equip && !has_judge) {
                state.stack.pop();
                return false;
            }
            state.open_decision(frame.owner);
            true
        }
        QIAOBIAN_MOVE_SELECT_DEST => {
            if qiaobian_dests_for_frame(state, &frame).is_empty() {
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
    }
}

fn qiaobian_prompt(state: &GameState, frame: &SkillActionFrame) -> Option<PromptKind> {
    match frame.stage {
        QIAOBIAN_SELECT_DISCARD => Some(PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            selectable_cards: state.zones.hand(frame.owner).to_vec(),
            reason: SelectCardsReason::QiaobianSkip,
            is_combinatorial: false,
        }),
        QIAOBIAN_DRAW_SELECT_TARGETS => {
            let eligible = other_alive_seats_with_hand(state, frame.owner);
            let max_count = 2u8.min(eligible.len() as u8);
            Some(PromptKind::SelectTargets {
                min_count: 1,
                max_count,
                allow_pass: false,
                eligible_targets: eligible.as_slice().to_vec(),
                reason: SelectTargetsReason::QiaobianDraw,
            })
        }
        QIAOBIAN_MOVE_SELECT_SOURCE => {
            let eligible = qiaobian_movable_sources(state, frame.owner);
            Some(PromptKind::SelectTargets {
                min_count: 1,
                max_count: 1,
                allow_pass: true,
                eligible_targets: eligible.as_slice().to_vec(),
                reason: SelectTargetsReason::QiaobianMoveSource,
            })
        }
        QIAOBIAN_MOVE_PICK_CARD => {
            let src = frame.target?;
            let equips: Vec<CardView> = EquipSlot::ALL
                .iter()
                .filter(|&&slot| qiaobian_equip_slot_movable(state, src, slot))
                .filter_map(|&slot| state.zones.equip(src, slot).map(CardView::from_card_id))
                .collect();
            let judge_zone: Vec<JudgeCardView> = state
                .zones
                .judge_zone(src)
                .iter()
                .filter(|jc| qiaobian_judge_card_movable(state, src, jc.virtual_as))
                .map(|jc| JudgeCardView {
                    card: CardView::from_card_id(jc.card_id),
                    virtual_as: jc.virtual_as,
                })
                .collect();
            Some(PromptKind::ChooseZoneCard {
                target: src,
                hand_slots: Vec::new(),
                allow_hand: false,
                allow_equip: !equips.is_empty(),
                allow_judge: !judge_zone.is_empty(),
                equips,
                judge_zone,
                reason: ChooseZoneReason::QiaobianMove,
            })
        }
        QIAOBIAN_MOVE_SELECT_DEST => {
            let eligible = qiaobian_dests_for_frame(state, frame);
            Some(PromptKind::SelectTargets {
                min_count: 1,
                max_count: 1,
                allow_pass: false,
                eligible_targets: eligible.as_slice().to_vec(),
                reason: SelectTargetsReason::QiaobianMoveDest,
            })
        }
        _ => None,
    }
}

fn qiaobian_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    match frame.stage {
        QIAOBIAN_SELECT_DISCARD => Some("SelectCards"),
        QIAOBIAN_DRAW_SELECT_TARGETS | QIAOBIAN_MOVE_SELECT_SOURCE | QIAOBIAN_MOVE_SELECT_DEST => {
            Some("SelectTargets")
        }
        QIAOBIAN_MOVE_PICK_CARD => Some("ChooseZoneCard"),
        _ => None,
    }
}

fn qiaobian_validate(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match frame.stage {
        QIAOBIAN_SELECT_DISCARD => match action {
            Action::Pass => Ok(()),
            Action::ConfirmCards { cards } => {
                if cards.len() != 1 {
                    return Err(ActionError::CardCountOutOfRange {
                        min: 1,
                        max: 1,
                        actual: cards.len() as u8,
                    });
                }
                if state.zones.zone_of(cards[0]) != Zone::Hand(frame.owner) {
                    return Err(ActionError::InvalidCardSelection(format!(
                        "card {:?} is not in {:?}'s hand",
                        cards[0], frame.owner
                    )));
                }
                Ok(())
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        QIAOBIAN_DRAW_SELECT_TARGETS => match action {
            Action::ConfirmTargets { targets } => {
                let eligible = other_alive_seats_with_hand(state, frame.owner);
                let max_count = 2usize.min(eligible.len());
                if targets.is_empty() || targets.len() > max_count {
                    return Err(ActionError::InvalidTargetSelection(
                        "Qiaobian draw target count out of range".into(),
                    ));
                }
                for (i, &t) in targets.iter().enumerate() {
                    if targets[..i].contains(&t)
                        || t == frame.owner
                        || !state.players[t.index()].alive
                        || state.zones.hand(t).is_empty()
                    {
                        return Err(ActionError::InvalidTargetSelection(format!(
                            "invalid Qiaobian draw target {t:?}"
                        )));
                    }
                }
                Ok(())
            }
            Action::Pass => Err(ActionError::PassNotAllowed),
            _ => Err(ActionError::WrongActionForPrompt),
        },
        QIAOBIAN_MOVE_SELECT_SOURCE => match action {
            Action::Pass => Ok(()),
            Action::ConfirmTargets { targets } => {
                if targets.len() != 1 {
                    return Err(ActionError::InvalidTargetSelection(
                        "Qiaobian move source requires exactly 1 target".into(),
                    ));
                }
                let src = targets[0];
                if !qiaobian_movable_sources(state, frame.owner).contains(&src) {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "{src:?} has no movable field card"
                    )));
                }
                Ok(())
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        QIAOBIAN_MOVE_PICK_CARD => {
            let Some(src) = frame.target else {
                return Err(ActionError::NoActivePrompt);
            };
            match action {
                Action::PickZoneCard { pick } => match pick {
                    ZoneCardPick::Hand { .. } => Err(ActionError::InvalidZonePick(
                        "hand pick not allowed for Qiaobian".into(),
                    )),
                    ZoneCardPick::Equip { slot } => {
                        if qiaobian_equip_slot_movable(state, src, *slot) {
                            Ok(())
                        } else {
                            Err(ActionError::InvalidZonePick(format!(
                                "equip slot {slot:?} on {src:?} is not movable"
                            )))
                        }
                    }
                    ZoneCardPick::Judge { index } => {
                        if qiaobian_movable_judge_card(state, src, *index).is_some() {
                            Ok(())
                        } else {
                            Err(ActionError::InvalidZonePick(format!(
                                "judge index {index} out of bounds for movable judge cards on {src:?}"
                            )))
                        }
                    }
                },
                _ => Err(ActionError::WrongActionForPrompt),
            }
        }
        QIAOBIAN_MOVE_SELECT_DEST => match action {
            Action::ConfirmTargets { targets } => {
                if targets.len() != 1 {
                    return Err(ActionError::InvalidTargetSelection(
                        "Qiaobian move destination requires exactly 1 target".into(),
                    ));
                }
                let dst = targets[0];
                if !qiaobian_dests_for_frame(state, frame).contains(&dst) {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "{dst:?} is not a valid Qiaobian move destination"
                    )));
                }
                Ok(())
            }
            Action::Pass => Err(ActionError::PassNotAllowed),
            _ => Err(ActionError::WrongActionForPrompt),
        },
        _ => Err(ActionError::NoActivePrompt),
    }
}

fn qiaobian_apply<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    mut frame: SkillActionFrame,
    action: Action,
    sink: &mut S,
) {
    match (frame.stage, action) {
        (QIAOBIAN_SELECT_DISCARD, Action::ConfirmCards { cards }) => {
            let Some(&card_id) = cards.first() else {
                state.stack.pop();
                return;
            };
            let phase_code = frame.aux[3];
            if let Some(pf) = subject_phase_frame_mut(state, frame.subject_frame_idx) {
                pf.stage = PhaseStage::Exit;
            }
            if let Some(phase) = qiaobian_code_to_phase(phase_code) {
                sink.emit(GameEvent::PhaseSkipped {
                    seat: frame.owner,
                    phase,
                });
            }
            match phase_code {
                QIAOBIAN_PHASE_DRAW => {
                    frame.stage = QIAOBIAN_DRAW_SELECT_TARGETS;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SkillAction(frame);
                    }
                }
                QIAOBIAN_PHASE_PLAY => {
                    frame.stage = QIAOBIAN_MOVE_SELECT_SOURCE;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SkillAction(frame);
                    }
                }
                _ => {
                    state.stack.pop();
                }
            }
            push_move_cards(
                state,
                &[(card_id, Zone::DiscardPile, None)],
                MoveReason::Discard,
                Some(actor),
            );
        }
        (QIAOBIAN_DRAW_SELECT_TARGETS, Action::ConfirmTargets { targets }) => {
            frame.targets.clear();
            for &t in &targets {
                let _ = frame.targets.try_push(t);
            }
            frame.aux[0] = 0;
            frame.stage = QIAOBIAN_DRAW_PICK_LOOP;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SkillAction(frame);
            }
        }
        (QIAOBIAN_MOVE_SELECT_SOURCE, Action::ConfirmTargets { targets }) => {
            let Some(&src) = targets.first() else {
                state.stack.pop();
                return;
            };
            frame.target = Some(src);
            frame.stage = QIAOBIAN_MOVE_PICK_CARD;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SkillAction(frame);
            }
        }
        (QIAOBIAN_MOVE_PICK_CARD, Action::PickZoneCard { pick }) => {
            let Some(src) = frame.target else {
                state.stack.pop();
                return;
            };
            match pick {
                ZoneCardPick::Equip { slot } => {
                    let Some(card_id) = state.zones.equip(src, slot) else {
                        state.stack.pop();
                        return;
                    };
                    frame.card = Some(card_id);
                    frame.aux[0] = QIAOBIAN_KIND_EQUIP;
                    frame.aux[1] = slot.index() as u8;
                    frame.stage = QIAOBIAN_MOVE_SELECT_DEST;
                    if let Some(slot_entry) = state.stack.last_mut() {
                        slot_entry.frame = Frame::SkillAction(frame);
                    }
                }
                ZoneCardPick::Judge { index } => {
                    let Some(jc) = qiaobian_movable_judge_card(state, src, index) else {
                        state.stack.pop();
                        return;
                    };
                    frame.card = Some(jc.card_id);
                    frame.aux[0] = QIAOBIAN_KIND_JUDGE;
                    frame.aux[1] = delayed_trick_code(jc.virtual_as);
                    frame.stage = QIAOBIAN_MOVE_SELECT_DEST;
                    if let Some(slot_entry) = state.stack.last_mut() {
                        slot_entry.frame = Frame::SkillAction(frame);
                    }
                }
                ZoneCardPick::Hand { .. } => {
                    state.stack.pop();
                }
            }
        }
        (QIAOBIAN_MOVE_SELECT_DEST, Action::ConfirmTargets { targets }) => {
            state.stack.pop();
            let Some(&dst) = targets.first() else {
                return;
            };
            let Some(card_id) = frame.card else {
                return;
            };
            match frame.aux[0] {
                QIAOBIAN_KIND_EQUIP => {
                    if let Some(slot) = code_to_equip_slot(frame.aux[1]) {
                        push_move_cards(
                            state,
                            &[(card_id, Zone::EquipmentZone(dst, slot), None)],
                            MoveReason::Rule,
                            Some(actor),
                        );
                    }
                }
                QIAOBIAN_KIND_JUDGE => {
                    if let Some(kind) = code_to_delayed_trick(frame.aux[1]) {
                        push_move_cards(
                            state,
                            &[(card_id, Zone::JudgeZone(dst), Some(kind))],
                            MoveReason::Rule,
                            Some(actor),
                        );
                    }
                }
                _ => {}
            }
        }
        _ => {
            state.stack.pop();
        }
    }
}
