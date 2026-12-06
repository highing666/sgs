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
use crate::engine::decision::{CardPool, Decision, ValidatedPick};
use crate::engine::judge::{
    can_seat_retrial, has_eligible_retrial_card, push_judge, push_retrial_select,
};
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::skills::{
    find_lord_with_skill, is_phase_once_used, mark_phase_once_used, push_skill_action,
    replace_top_skill_action, seat_has_active_skill, subject_damage_frame, subject_death_frame,
    subject_judge_frame, subject_phase_frame, subject_phase_frame_mut,
};
use crate::engine::tricks_single::{can_pindian, push_pindian};
use crate::engine::{ChooseZoneRequest, FrameReturn, push_choose_zone_card};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, ChooseZoneReason, SelectCardsReason, SelectTargetsReason, SkillSource,
    UsableSkillHint,
};
use crate::queries::{
    ZoneFilter, alive_seats_in_order, has_delayed_trick, in_attack_range, seat_has_pickable_card,
};
use crate::skills::{SkillId, Timing};
use crate::state::{
    Frame, GameState, PhaseStage, QiaobianMoveKind, RequestCardFrame, RetrialMode,
    SkillActionFrame, SkillActionState, WeiSkillState,
};
use crate::types::{
    CARD_COUNT, CardColor, CardId, CardKind, DamageElement, EquipSlot, FixedVec, JudgeCard,
    Kingdom, MoveReason, Phase, SEAT_COUNT, Seat, Zone,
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
                SkillActionFrame::new(seat, SkillActionState::Wei(WeiSkillState::YijiDistribute)),
            );
            push_draw_cards(state, seat, 2, sink);
        }
        (SkillId::Tuxi, Timing::PhaseDrawCount) => {
            push_skill_action(
                state,
                SkillActionFrame::new(
                    seat,
                    SkillActionState::Wei(WeiSkillState::TuxiSelectTargets {
                        phase_frame_idx: subject_frame_idx,
                    }),
                ),
            );
        }
        (SkillId::Luoshen, Timing::PhasePrepareStart) => {
            push_skill_action(
                state,
                SkillActionFrame::new(
                    seat,
                    SkillActionState::Wei(WeiSkillState::LuoshenStartJudge),
                ),
            );
        }
        (SkillId::Jieming, Timing::Damaged) => {
            push_skill_action(
                state,
                SkillActionFrame::new(
                    seat,
                    SkillActionState::Wei(WeiSkillState::JiemingSelectTarget),
                ),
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
                SkillActionFrame::new(
                    seat,
                    SkillActionState::Wei(WeiSkillState::FangzhuSelectTarget),
                ),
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

pub(crate) fn step_skill_action(
    state: &mut GameState,
    owner: Seat,
    skill_state: WeiSkillState,
) -> bool {
    match skill_state {
        WeiSkillState::YijiDistribute => yiji_step(state, owner),
        WeiSkillState::TuxiSelectTargets { phase_frame_idx } => {
            tuxi_step_select_targets(state, owner, phase_frame_idx)
        }
        WeiSkillState::TuxiPickLoop { targets, cursor } => {
            tuxi_step_pick_loop(state, owner, targets, cursor)
        }
        WeiSkillState::LuoshenStartJudge => luoshen_step_start_judge(state, owner),
        WeiSkillState::LuoshenAskContinue => luoshen_step_ask_continue(state, owner),
        WeiSkillState::LuoshenAwaitJudge | WeiSkillState::LuoshenDone => {
            state.stack.pop();
            false
        }
        WeiSkillState::QuhuResolve { target, won } => quhu_step_resolve(state, owner, target, won),
        WeiSkillState::QuhuSelectVictim { target } => quhu_step_select_victim(state, owner, target),
        WeiSkillState::QuhuAwaitPindian { .. } => {
            state.stack.pop();
            false
        }
        WeiSkillState::JiemingSelectTarget => jieming_step(state, owner),
        WeiSkillState::FangzhuSelectTarget => fangzhu_step(state, owner),
        WeiSkillState::QiaobianSelectDiscard { .. } => qiaobian_step_select_discard(state, owner),
        WeiSkillState::QiaobianDrawSelectTargets => qiaobian_step_draw_select_targets(state, owner),
        WeiSkillState::QiaobianDrawPickLoop { targets, cursor } => {
            qiaobian_step_draw_pick_loop(state, owner, targets, cursor)
        }
        WeiSkillState::QiaobianMoveSelectSource => qiaobian_step_move_select_source(state, owner),
        WeiSkillState::QiaobianMovePickCard { source } => {
            qiaobian_step_move_pick_card(state, owner, source)
        }
        WeiSkillState::QiaobianMoveSelectDest { source, card, kind } => {
            qiaobian_step_move_select_dest(state, owner, source, card, kind)
        }
    }
}

pub(crate) fn skill_action_decision(
    state: &GameState,
    owner: Seat,
    skill_state: &WeiSkillState,
) -> Option<Decision> {
    match skill_state {
        WeiSkillState::YijiDistribute => {
            let eligible = other_alive_seats_in_order(state, owner);
            let max_assign = 2u8.min(state.zones.hand(owner).len() as u8);
            Some(
                Decision::distribute_cards(CardPool::hand(owner), eligible, 0, max_assign)
                    .max_targets(2),
            )
        }
        WeiSkillState::TuxiSelectTargets { phase_frame_idx } => {
            let eligible = other_alive_seats_with_hand(state, owner);
            let max_count = tuxi_max_targets(state, owner, *phase_frame_idx);
            Some(Decision::select_targets(
                eligible,
                1,
                max_count,
                SelectTargetsReason::Tuxi,
            ))
        }
        WeiSkillState::LuoshenAskContinue => Some(Decision::single_trigger_skill(
            Timing::PhasePrepareStart,
            SkillId::Luoshen,
        )),
        WeiSkillState::QuhuSelectVictim { target } => Some(Decision::select_targets(
            quhu_damage_victims(state, *target),
            1,
            1,
            SelectTargetsReason::QuhuDamage,
        )),
        WeiSkillState::JiemingSelectTarget => Some(Decision::select_targets(
            jieming_eligible_targets(state, owner),
            1,
            1,
            SelectTargetsReason::Jieming,
        )),
        WeiSkillState::FangzhuSelectTarget => Some(Decision::select_targets(
            other_alive_seats_in_order(state, owner),
            1,
            1,
            SelectTargetsReason::Fangzhu,
        )),
        WeiSkillState::QiaobianSelectDiscard { .. } => Some(
            Decision::select_cards(CardPool::hand(owner), 1, 1, SelectCardsReason::QiaobianSkip)
                .allow_pass(true),
        ),
        WeiSkillState::QiaobianDrawSelectTargets => {
            let eligible = other_alive_seats_with_hand(state, owner);
            let max_count = 2u8.min(eligible.len() as u8);
            Some(Decision::select_targets(
                eligible,
                1,
                max_count,
                SelectTargetsReason::QiaobianDraw,
            ))
        }
        WeiSkillState::QiaobianMoveSelectSource => Some(
            Decision::select_targets(
                qiaobian_movable_sources(state, owner),
                1,
                1,
                SelectTargetsReason::QiaobianMoveSource,
            )
            .allow_pass(true),
        ),
        WeiSkillState::QiaobianMovePickCard { source } => {
            Some(qiaobian_decision_move_pick_card(state, *source))
        }
        WeiSkillState::QiaobianMoveSelectDest { source, card, kind } => {
            Some(Decision::select_targets(
                qiaobian_move_dests(state, *source, *card, *kind),
                1,
                1,
                SelectTargetsReason::QiaobianMoveDest,
            ))
        }
        WeiSkillState::TuxiPickLoop { .. }
        | WeiSkillState::LuoshenStartJudge
        | WeiSkillState::LuoshenAwaitJudge
        | WeiSkillState::LuoshenDone
        | WeiSkillState::QuhuAwaitPindian { .. }
        | WeiSkillState::QuhuResolve { .. }
        | WeiSkillState::QiaobianDrawPickLoop { .. } => None,
    }
}

pub(crate) fn apply_skill_action<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    owner: Seat,
    skill_state: WeiSkillState,
    action: Action,
    validated_pick: ValidatedPick,
    sink: &mut S,
) {
    match skill_state {
        WeiSkillState::YijiDistribute => yiji_apply(state, actor, action),
        WeiSkillState::TuxiSelectTargets { phase_frame_idx } => {
            tuxi_apply(state, owner, phase_frame_idx, action)
        }
        WeiSkillState::LuoshenAskContinue => luoshen_apply(state, actor, owner, action, sink),
        WeiSkillState::QuhuSelectVictim { target } => quhu_apply(state, target, action),
        WeiSkillState::JiemingSelectTarget => jieming_apply(state, action, sink),
        WeiSkillState::FangzhuSelectTarget => fangzhu_apply(state, owner, action, sink),
        WeiSkillState::QiaobianSelectDiscard {
            phase,
            phase_frame_idx,
        } => {
            qiaobian_apply_select_discard(state, actor, owner, phase, phase_frame_idx, action, sink)
        }
        WeiSkillState::QiaobianDrawSelectTargets => {
            qiaobian_apply_draw_select_targets(state, owner, action)
        }
        WeiSkillState::QiaobianMoveSelectSource => {
            qiaobian_apply_move_select_source(state, owner, action)
        }
        WeiSkillState::QiaobianMovePickCard { source } => {
            qiaobian_apply_move_pick_card(state, owner, source, validated_pick)
        }
        WeiSkillState::QiaobianMoveSelectDest { card, kind, .. } => {
            qiaobian_apply_move_select_dest(state, actor, card, kind, action)
        }
        WeiSkillState::TuxiPickLoop { .. }
        | WeiSkillState::LuoshenStartJudge
        | WeiSkillState::LuoshenAwaitJudge
        | WeiSkillState::LuoshenDone
        | WeiSkillState::QuhuAwaitPindian { .. }
        | WeiSkillState::QuhuResolve { .. }
        | WeiSkillState::QiaobianDrawPickLoop { .. } => {
            state.stack.pop();
        }
    }
}

pub(crate) fn on_skill_action_return(
    state: &mut GameState,
    parent_idx: usize,
    owner: Seat,
    skill_state: WeiSkillState,
    ret: FrameReturn,
) {
    match skill_state {
        WeiSkillState::LuoshenAwaitJudge => luoshen_on_return(state, parent_idx, owner, ret),
        WeiSkillState::QuhuAwaitPindian { target } => {
            quhu_on_return(state, parent_idx, owner, target, ret)
        }
        _ => {}
    }
}

// =============================================================================
// 界郭嘉: 【遗计】(`Yiji`)
// =============================================================================

fn yiji_step(state: &mut GameState, owner: Seat) -> bool {
    if !state.players[owner.index()].alive
        || state.zones.hand(owner).is_empty()
        || other_alive_seats_in_order(state, owner).is_empty()
    {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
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

fn tuxi_max_targets(state: &GameState, owner: Seat, phase_frame_idx: Option<u8>) -> u8 {
    let draw_count = subject_phase_frame(state, phase_frame_idx).map_or(0, |pf| pf.draw_count);
    let eligible_len = other_alive_seats_with_hand(state, owner).len() as u8;
    draw_count.min(eligible_len)
}

fn tuxi_step_select_targets(
    state: &mut GameState,
    owner: Seat,
    phase_frame_idx: Option<u8>,
) -> bool {
    if !state.players[owner.index()].alive || tuxi_max_targets(state, owner, phase_frame_idx) == 0 {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn tuxi_step_pick_loop(
    state: &mut GameState,
    owner: Seat,
    targets: FixedVec<Seat, 8>,
    mut cursor: u8,
) -> bool {
    if !state.players[owner.index()].alive {
        state.stack.pop();
        return false;
    }
    while let Some(&target) = targets.get(usize::from(cursor)) {
        cursor = cursor.saturating_add(1);
        if state.players[target.index()].alive && !state.zones.hand(target).is_empty() {
            replace_top_skill_action(
                state,
                SkillActionFrame::new(
                    owner,
                    SkillActionState::Wei(WeiSkillState::TuxiPickLoop { targets, cursor }),
                ),
            );
            push_choose_zone_card(
                state,
                ChooseZoneRequest {
                    allow_hand: true,
                    allow_equip: false,
                    allow_judge: false,
                    reason: ChooseZoneReason::Tuxi,
                    ..ChooseZoneRequest::new(owner, target, Zone::Hand(owner), MoveReason::Obtain)
                },
            );
            return false;
        }
    }
    state.stack.pop();
    false
}

fn tuxi_apply(state: &mut GameState, owner: Seat, phase_frame_idx: Option<u8>, action: Action) {
    if let Action::ConfirmTargets { targets } = action {
        let reduce = targets.len() as u8;
        if let Some(pf) = subject_phase_frame_mut(state, phase_frame_idx) {
            pf.draw_count = pf.draw_count.saturating_sub(reduce);
        }
        let mut chosen = FixedVec::<Seat, 8>::new();
        for &t in &targets {
            let _ = chosen.try_push(t);
        }
        replace_top_skill_action(
            state,
            SkillActionFrame::new(
                owner,
                SkillActionState::Wei(WeiSkillState::TuxiPickLoop {
                    targets: chosen,
                    cursor: 0,
                }),
            ),
        );
    } else {
        state.stack.pop();
    }
}

// =============================================================================
// 界甄姬: 【洛神】(`Luoshen`)
// =============================================================================

fn luoshen_step_start_judge(state: &mut GameState, owner: Seat) -> bool {
    if !state.players[owner.index()].alive {
        state.stack.pop();
        return false;
    }
    replace_top_skill_action(
        state,
        SkillActionFrame::new(
            owner,
            SkillActionState::Wei(WeiSkillState::LuoshenAwaitJudge),
        ),
    );
    push_judge(state, owner);
    false
}

fn luoshen_step_ask_continue(state: &mut GameState, owner: Seat) -> bool {
    if !state.players[owner.index()].alive || !seat_has_active_skill(state, owner, SkillId::Luoshen)
    {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn luoshen_apply<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    owner: Seat,
    action: Action,
    sink: &mut S,
) {
    if matches!(
        action,
        Action::TriggerSkill {
            skill_id: SkillId::Luoshen,
        }
    ) {
        sink.emit(GameEvent::SkillTriggered {
            seat: actor,
            skill_id: SkillId::Luoshen,
            timing: Timing::PhasePrepareStart,
        });
        replace_top_skill_action(
            state,
            SkillActionFrame::new(
                owner,
                SkillActionState::Wei(WeiSkillState::LuoshenStartJudge),
            ),
        );
    } else {
        state.stack.pop();
    }
}

fn luoshen_on_return(state: &mut GameState, parent_idx: usize, owner: Seat, ret: FrameReturn) {
    if let FrameReturn::Judge(opt_res) = ret {
        if let Some(res) = opt_res
            && res.suit.color() == CardColor::Black
            && state.players[owner.index()].alive
        {
            state.stack.as_mut_slice()[parent_idx].frame =
                Frame::SkillAction(SkillActionFrame::new(
                    owner,
                    SkillActionState::Wei(WeiSkillState::LuoshenAskContinue),
                ));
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
            state.stack.as_mut_slice()[parent_idx].frame = Frame::SkillAction(
                SkillActionFrame::new(owner, SkillActionState::Wei(WeiSkillState::LuoshenDone)),
            );
        }
    }
}

// =============================================================================
// 荀彧: 【驱虎】(`Quhu`)
// =============================================================================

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
        SkillActionFrame::new(
            actor,
            SkillActionState::Wei(WeiSkillState::QuhuAwaitPindian { target }),
        ),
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

fn quhu_step_resolve(state: &mut GameState, owner: Seat, pindian_target: Seat, won: bool) -> bool {
    if !state.players[owner.index()].alive || !state.players[pindian_target.index()].alive {
        state.stack.pop();
        return false;
    }
    if won {
        // Initiator won Pindian -> choose victim in pindian_target's attack range (if any).
        if quhu_damage_victims(state, pindian_target).is_empty() {
            state.stack.pop();
            return false;
        }
        replace_top_skill_action(
            state,
            SkillActionFrame::new(
                owner,
                SkillActionState::Wei(WeiSkillState::QuhuSelectVictim {
                    target: pindian_target,
                }),
            ),
        );
        state.open_decision(owner);
        true
    } else {
        // Initiator lost or tied -> pindian_target deals 1 normal Damage to owner.
        state.stack.pop();
        push_damage(
            state,
            Some(pindian_target),
            owner,
            1,
            DamageElement::Normal,
            false,
            None,
        );
        false
    }
}

fn quhu_step_select_victim(state: &mut GameState, owner: Seat, pindian_target: Seat) -> bool {
    if !state.players[owner.index()].alive
        || !state.players[pindian_target.index()].alive
        || quhu_damage_victims(state, pindian_target).is_empty()
    {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn quhu_apply(state: &mut GameState, pindian_target: Seat, action: Action) {
    state.stack.pop();
    if let Action::ConfirmTargets { targets } = action
        && let Some(&victim) = targets.first()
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
    owner: Seat,
    target: Seat,
    ret: FrameReturn,
) {
    if let FrameReturn::Pindian(outcome) = ret {
        state.stack.as_mut_slice()[parent_idx].frame = Frame::SkillAction(SkillActionFrame::new(
            owner,
            SkillActionState::Wei(WeiSkillState::QuhuResolve {
                target,
                won: outcome.initiator_won,
            }),
        ));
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

fn jieming_step(state: &mut GameState, owner: Seat) -> bool {
    if !state.players[owner.index()].alive || jieming_eligible_targets(state, owner).is_empty() {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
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

fn fangzhu_step(state: &mut GameState, owner: Seat) -> bool {
    if !state.players[owner.index()].alive || other_alive_seats_in_order(state, owner).is_empty() {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn fangzhu_apply<S: EventSink>(state: &mut GameState, owner: Seat, action: Action, sink: &mut S) {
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
        let owner_player = &state.players[owner.index()];
        let lost_hp = (owner_player.max_hp - owner_player.hp).max(0) as u8;
        if lost_hp > 0 {
            push_draw_cards(state, target, lost_hp, sink);
        }
    }
}

// =============================================================================
// 张郃: 【巧变】(`Qiaobian`) — Contiguous 6-Stage Continuation
// =============================================================================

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

fn qiaobian_move_dests(
    state: &GameState,
    source: Seat,
    card: CardId,
    kind: QiaobianMoveKind,
) -> FixedVec<Seat, 8> {
    match kind {
        QiaobianMoveKind::Equip(slot) => {
            if state.zones.equip(source, slot) != Some(card) {
                return FixedVec::new();
            }
            qiaobian_equip_dests(state, source, slot)
        }
        QiaobianMoveKind::Judge(virtual_as) => {
            if !state
                .zones
                .judge_zone(source)
                .iter()
                .any(|jc| jc.card_id == card && jc.virtual_as == virtual_as)
            {
                return FixedVec::new();
            }
            qiaobian_judge_dests(state, source, virtual_as)
        }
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
        && matches!(
            pf.phase,
            Phase::Judge | Phase::Draw | Phase::Play | Phase::Discard
        )
    {
        push_skill_action(
            state,
            SkillActionFrame::new(
                seat,
                SkillActionState::Wei(WeiSkillState::QiaobianSelectDiscard {
                    phase: pf.phase,
                    phase_frame_idx: subject_frame_idx,
                }),
            ),
        );
    }
}

fn qiaobian_step_select_discard(state: &mut GameState, owner: Seat) -> bool {
    if !state.players[owner.index()].alive || state.zones.hand(owner).is_empty() {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn qiaobian_step_draw_select_targets(state: &mut GameState, owner: Seat) -> bool {
    if !state.players[owner.index()].alive || other_alive_seats_with_hand(state, owner).is_empty() {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn qiaobian_step_draw_pick_loop(
    state: &mut GameState,
    owner: Seat,
    targets: FixedVec<Seat, 8>,
    mut cursor: u8,
) -> bool {
    if !state.players[owner.index()].alive {
        state.stack.pop();
        return false;
    }
    while let Some(&target) = targets.get(usize::from(cursor)) {
        cursor = cursor.saturating_add(1);
        if state.players[target.index()].alive && !state.zones.hand(target).is_empty() {
            replace_top_skill_action(
                state,
                SkillActionFrame::new(
                    owner,
                    SkillActionState::Wei(WeiSkillState::QiaobianDrawPickLoop { targets, cursor }),
                ),
            );
            push_choose_zone_card(
                state,
                ChooseZoneRequest {
                    allow_hand: true,
                    allow_equip: false,
                    allow_judge: false,
                    reason: ChooseZoneReason::QiaobianDraw,
                    ..ChooseZoneRequest::new(owner, target, Zone::Hand(owner), MoveReason::Obtain)
                },
            );
            return false;
        }
    }
    state.stack.pop();
    false
}

fn qiaobian_step_move_select_source(state: &mut GameState, owner: Seat) -> bool {
    if !state.players[owner.index()].alive || qiaobian_movable_sources(state, owner).is_empty() {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn qiaobian_step_move_pick_card(state: &mut GameState, owner: Seat, source: Seat) -> bool {
    if !state.players[owner.index()].alive || !state.players[source.index()].alive {
        state.stack.pop();
        return false;
    }
    let has_equip = EquipSlot::ALL
        .iter()
        .any(|&slot| qiaobian_equip_slot_movable(state, source, slot));
    let has_judge = state
        .zones
        .judge_zone(source)
        .iter()
        .any(|jc| qiaobian_judge_card_movable(state, source, jc.virtual_as));
    if !has_equip && !has_judge {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn qiaobian_step_move_select_dest(
    state: &mut GameState,
    owner: Seat,
    source: Seat,
    card: CardId,
    kind: QiaobianMoveKind,
) -> bool {
    if !state.players[owner.index()].alive
        || qiaobian_move_dests(state, source, card, kind).is_empty()
    {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn qiaobian_decision_move_pick_card(state: &GameState, source: Seat) -> Decision {
    let mut equip_mask = 0u8;
    for slot in EquipSlot::ALL {
        if qiaobian_equip_slot_movable(state, source, slot) {
            equip_mask |= 1 << slot.index();
        }
    }
    let mut judge_cards = FixedVec::<JudgeCard, 4>::new();
    for &jc in state.zones.judge_zone(source) {
        if qiaobian_judge_card_movable(state, source, jc.virtual_as) {
            let _ = judge_cards.try_push(jc);
        }
    }
    Decision::choose_zone_card(source, ChooseZoneReason::QiaobianMove)
        .with_filtered_equips(state, equip_mask)
        .with_filtered_judge(judge_cards)
}

fn qiaobian_apply_select_discard<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    owner: Seat,
    phase: Phase,
    phase_frame_idx: Option<u8>,
    action: Action,
    sink: &mut S,
) {
    let Action::ConfirmCards { cards } = action else {
        state.stack.pop();
        return;
    };
    let Some(&card_id) = cards.first() else {
        state.stack.pop();
        return;
    };
    if let Some(pf) = subject_phase_frame_mut(state, phase_frame_idx) {
        pf.stage = PhaseStage::Exit;
    }
    sink.emit(GameEvent::PhaseSkipped { seat: owner, phase });
    match phase {
        Phase::Draw => replace_top_skill_action(
            state,
            SkillActionFrame::new(
                owner,
                SkillActionState::Wei(WeiSkillState::QiaobianDrawSelectTargets),
            ),
        ),
        Phase::Play => replace_top_skill_action(
            state,
            SkillActionFrame::new(
                owner,
                SkillActionState::Wei(WeiSkillState::QiaobianMoveSelectSource),
            ),
        ),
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

fn qiaobian_apply_draw_select_targets(state: &mut GameState, owner: Seat, action: Action) {
    if let Action::ConfirmTargets { targets } = action {
        let mut chosen = FixedVec::<Seat, 8>::new();
        for &t in &targets {
            let _ = chosen.try_push(t);
        }
        replace_top_skill_action(
            state,
            SkillActionFrame::new(
                owner,
                SkillActionState::Wei(WeiSkillState::QiaobianDrawPickLoop {
                    targets: chosen,
                    cursor: 0,
                }),
            ),
        );
    } else {
        state.stack.pop();
    }
}

fn qiaobian_apply_move_select_source(state: &mut GameState, owner: Seat, action: Action) {
    if let Action::ConfirmTargets { targets } = action
        && let Some(&source) = targets.first()
    {
        replace_top_skill_action(
            state,
            SkillActionFrame::new(
                owner,
                SkillActionState::Wei(WeiSkillState::QiaobianMovePickCard { source }),
            ),
        );
    } else {
        state.stack.pop();
    }
}

fn qiaobian_apply_move_pick_card(
    state: &mut GameState,
    owner: Seat,
    source: Seat,
    validated_pick: ValidatedPick,
) {
    match validated_pick {
        ValidatedPick::EquipCard { slot, card_id } => {
            replace_top_skill_action(
                state,
                SkillActionFrame::new(
                    owner,
                    SkillActionState::Wei(WeiSkillState::QiaobianMoveSelectDest {
                        source,
                        card: card_id,
                        kind: QiaobianMoveKind::Equip(slot),
                    }),
                ),
            );
        }
        ValidatedPick::JudgeCard { judge_card } => {
            replace_top_skill_action(
                state,
                SkillActionFrame::new(
                    owner,
                    SkillActionState::Wei(WeiSkillState::QiaobianMoveSelectDest {
                        source,
                        card: judge_card.card_id,
                        kind: QiaobianMoveKind::Judge(judge_card.virtual_as),
                    }),
                ),
            );
        }
        ValidatedPick::None | ValidatedPick::HandCard { .. } => {
            state.stack.pop();
        }
    }
}

fn qiaobian_apply_move_select_dest(
    state: &mut GameState,
    actor: Seat,
    card: CardId,
    kind: QiaobianMoveKind,
    action: Action,
) {
    state.stack.pop();
    let Action::ConfirmTargets { targets } = action else {
        return;
    };
    let Some(&dst) = targets.first() else {
        return;
    };
    match kind {
        QiaobianMoveKind::Equip(slot) => {
            push_move_cards(
                state,
                &[(card, Zone::EquipmentZone(dst, slot), None)],
                MoveReason::Rule,
                Some(actor),
            );
        }
        QiaobianMoveKind::Judge(virtual_as) => {
            push_move_cards(
                state,
                &[(card, Zone::JudgeZone(dst), Some(virtual_as))],
                MoveReason::Rule,
                Some(actor),
            );
        }
    }
}
