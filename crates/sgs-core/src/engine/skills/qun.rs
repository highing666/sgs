//! Qun faction 6 generals (14 skills):
//! - 标华佗 (`Jijiu` [VIRTUAL_CONVERSIONS], `Qingnang`)
//! - 界吕布 (`Wushuang` [passive], `Liyu`)
//! - 界貂蝉 (`Lijian`, `Biyue`)
//! - 袁绍 (`Luanji` [VIRTUAL_CONVERSIONS], `Xueyi` [passive])
//! - 张角 (`Leiji`, `Guidao`, `Huangtian`)
//! - 贾诩 (`Wansha` [passive], `Luanwu`, `Weimu` [passive])

use crate::deck::card_def;
use crate::engine::combat::{push_damage, push_lose_hp, push_slash};
use crate::engine::judge::{
    can_seat_retrial, has_eligible_retrial_card, push_judge, push_retrial_select,
};
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::request_card::{CardRequest, push_request_card};
use crate::engine::skills::{
    SlashLimitMod, find_lord_with_skill, is_phase_once_used, mark_limited_skill_used,
    mark_phase_once_used, push_skill_action, replace_top_skill_action, seat_has_active_skill,
    slash_limit_modifier, subject_basic_effect_frame, subject_damage_frame, subject_judge_frame,
    subject_phase_frame,
};
use crate::engine::{ChooseZoneRequest, FrameReturn, push_choose_zone_card};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, ChooseZoneReason, PromptKind, RespondKind, SelectTargetsReason,
    SkillSource, UsableSkillHint,
};
use crate::queries::{
    ZoneFilter, alive_seats_in_order, distance, is_valid_card_target, seat_has_pickable_card,
};
use crate::skills::{SkillId, Timing};
use crate::state::{
    BasicEffectFrame, BasicEffectKind, Frame, GameState, QunSkillState, RequestCardKind,
    RetrialMode, SingleTrickFrame, SingleTrickStage, SkillActionFrame, SkillActionState,
    StackEntry,
};
use crate::types::{
    CardCategory, CardId, CardKind, CardPlay, DamageElement, EquipSlot, FixedVec, Gender, Kingdom,
    MoveReason, Phase, SEAT_COUNT, Seat, Suit, Zone,
};

// =============================================================================
// Shared Qun Helpers
// =============================================================================

fn push_virtual_duel<S: EventSink>(
    state: &mut GameState,
    user: Seat,
    target: Seat,
    skill_id: SkillId,
    skip_nullify: bool,
    sink: &mut S,
) {
    let card_play = CardPlay::from_virtual(CardKind::Duel, &[], Some(skill_id));
    sink.emit_with(|| GameEvent::CardUsed {
        seat: user,
        kind: CardKind::Duel,
        cards: Vec::new(),
        targets: vec![target],
    });
    let duel_req_target = crate::engine::skills::duel_slashes_required(state, user);
    let duel_req_user = crate::engine::skills::duel_slashes_required(state, target);
    state
        .stack
        .push(StackEntry::new(Frame::SingleTrick(SingleTrickFrame {
            user,
            target,
            secondary_target: None,
            card_play,
            stage: SingleTrickStage::CardUsing,
            nullified: false,
            skip_nullify,
            before_effect_checked: false,
            duel_slashes_required_by_target: duel_req_target,
            duel_slashes_required_by_user: duel_req_user,
        })));
}

// =============================================================================
// Faction Dispatch Entry Points
// =============================================================================

pub(crate) fn trigger_condition_met(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    _move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> bool {
    match (skill_id, timing) {
        (SkillId::Liyu, Timing::DamageDealt) => subject_damage_frame(state, subject_frame_idx)
            .is_some_and(|dmg| {
                !dmg.prevented
                    && dmg.amount > 0
                    && dmg.source == Some(seat)
                    && !dmg.is_chained_propagation
                    && dmg.from_card.is_some_and(|cp| cp.kind.is_slash())
                    && dmg.target != seat
                    && state.players[dmg.target.index()].alive
                    && seat_has_pickable_card(
                        state,
                        seat,
                        dmg.target,
                        ZoneFilter::ALL_AREAS,
                        MoveReason::Obtain,
                    )
            }),
        (SkillId::Biyue, Timing::PhaseEndStart) => subject_phase_frame(state, subject_frame_idx)
            .is_some_and(|pf| pf.seat == seat && pf.phase == Phase::End),
        (SkillId::Leiji, Timing::CardUsing | Timing::CardResponded) => {
            subject_basic_effect_frame(state, subject_frame_idx)
                .is_some_and(|bef| bef.actor == seat && bef.card_play.kind == CardKind::Jink)
        }
        (SkillId::Guidao, Timing::JudgeRetrial) => {
            subject_judge_frame(state, subject_frame_idx).is_some()
                && can_seat_retrial(state, seat)
                && has_eligible_retrial_card(state, seat, true, true)
        }
        _ => false,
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
        (SkillId::Liyu, Timing::DamageDealt) => {
            liyu_execute_trigger(state, seat, subject_frame_idx);
        }
        (SkillId::Biyue, Timing::PhaseEndStart) => {
            let draw_count = if state.zones.hand(seat).is_empty() {
                2
            } else {
                1
            };
            push_draw_cards(state, seat, draw_count, sink);
        }
        (SkillId::Leiji, Timing::CardUsing | Timing::CardResponded) => {
            push_skill_action(
                state,
                SkillActionFrame::new(
                    seat,
                    SkillActionState::Qun(QunSkillState::LeijiSelectTarget),
                ),
            );
        }
        (SkillId::Guidao, Timing::JudgeRetrial) => {
            push_retrial_select(state, seat, RetrialMode::ReplaceAndObtainOld, true, true);
        }
        _ => {}
    }
}

pub(crate) fn collect_active_skill_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    if can_use_qingnang(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Qingnang,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if can_use_lijian(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Lijian,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if can_use_huangtian(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Huangtian,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if can_use_luanwu(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Luanwu,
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
        SkillId::Qingnang => Some(qingnang_validate_active(
            state, actor, cards, targets, option,
        )),
        SkillId::Lijian => Some(lijian_validate_active(state, actor, cards, targets, option)),
        SkillId::Huangtian => Some(huangtian_validate_active(
            state, actor, cards, targets, option,
        )),
        SkillId::Luanwu => Some(luanwu_validate_active(state, actor, cards, targets, option)),
        _ => None,
    }
}

pub(crate) fn apply_active_skill<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: &[CardId],
    targets: &[Seat],
    _option: Option<u8>,
    sink: &mut S,
) -> bool {
    match skill_id {
        SkillId::Qingnang => qingnang_apply_active(state, actor, cards, targets, sink),
        SkillId::Lijian => lijian_apply_active(state, actor, cards, targets, sink),
        SkillId::Huangtian => huangtian_apply_active(state, actor, cards, sink),
        SkillId::Luanwu => luanwu_apply_active(state, actor, sink),
        _ => false,
    }
}

pub(crate) fn enumerate_active_skill_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    qingnang_enumerate_actions(state, seat, out);
    lijian_enumerate_actions(state, seat, out);
    huangtian_enumerate_actions(state, seat, out);
    if can_use_luanwu(state, seat) {
        out.push(Action::UseActiveSkill {
            skill_id: SkillId::Luanwu,
            cards: Vec::new(),
            targets: Vec::new(),
            option: None,
        });
    }
}

pub(crate) fn step_skill_action<S: EventSink>(
    state: &mut GameState,
    owner: Seat,
    skill_state: QunSkillState,
    sink: &mut S,
) -> bool {
    match skill_state {
        QunSkillState::LiyuPickCard { injured } => liyu_step_pick_card(state, owner, injured),
        QunSkillState::LiyuAfterPick { injured, picked } => {
            liyu_step_after_pick(state, owner, injured, picked, sink)
        }
        QunSkillState::LiyuSelectDuelTarget { injured } => {
            liyu_step_select_duel_target(state, owner, injured)
        }
        QunSkillState::LijianStartDuel {
            defender,
            duel_user,
        } => lijian_step(state, defender, duel_user, sink),
        QunSkillState::LeijiSelectTarget => leiji_step_select_target(state, owner),
        QunSkillState::LeijiAfterJudge { target, is_spade } => {
            leiji_step_after_judge(state, owner, target, is_spade)
        }
        QunSkillState::LuanwuNextSeat { order, cursor } => {
            luanwu_step_next_seat(state, owner, order, cursor)
        }
        QunSkillState::LuanwuSelectTarget {
            order,
            cursor,
            responder,
        } => luanwu_step_select_target(state, owner, order, cursor, responder),
        QunSkillState::LuanwuAwaitSlash { order, cursor, .. } => {
            replace_top_skill_action(
                state,
                SkillActionFrame::new(
                    owner,
                    SkillActionState::Qun(QunSkillState::LuanwuNextSeat { order, cursor }),
                ),
            );
            false
        }
    }
}

pub(crate) fn skill_action_prompt(
    state: &GameState,
    owner: Seat,
    skill_state: &QunSkillState,
) -> Option<PromptKind> {
    match skill_state {
        QunSkillState::LiyuSelectDuelTarget { injured } => {
            Some(liyu_prompt(state, owner, *injured))
        }
        QunSkillState::LeijiSelectTarget => Some(leiji_prompt(state, owner)),
        QunSkillState::LuanwuSelectTarget { responder, .. } => {
            Some(luanwu_prompt(state, *responder))
        }
        QunSkillState::LiyuPickCard { .. }
        | QunSkillState::LiyuAfterPick { .. }
        | QunSkillState::LijianStartDuel { .. }
        | QunSkillState::LeijiAfterJudge { .. }
        | QunSkillState::LuanwuNextSeat { .. }
        | QunSkillState::LuanwuAwaitSlash { .. } => None,
    }
}

pub(crate) fn skill_action_prompt_label(skill_state: &QunSkillState) -> Option<&'static str> {
    match skill_state {
        QunSkillState::LiyuSelectDuelTarget { .. }
        | QunSkillState::LeijiSelectTarget
        | QunSkillState::LuanwuSelectTarget { .. } => Some("SelectTargets"),
        QunSkillState::LiyuPickCard { .. }
        | QunSkillState::LiyuAfterPick { .. }
        | QunSkillState::LijianStartDuel { .. }
        | QunSkillState::LeijiAfterJudge { .. }
        | QunSkillState::LuanwuNextSeat { .. }
        | QunSkillState::LuanwuAwaitSlash { .. } => None,
    }
}

pub(crate) fn validate_skill_action(
    state: &GameState,
    owner: Seat,
    skill_state: &QunSkillState,
    action: &Action,
) -> Result<(), ActionError> {
    match skill_state {
        QunSkillState::LiyuSelectDuelTarget { injured } => {
            liyu_validate(state, owner, *injured, action)
        }
        QunSkillState::LeijiSelectTarget => leiji_validate(state, action),
        QunSkillState::LuanwuSelectTarget { responder, .. } => {
            luanwu_validate(state, *responder, action)
        }
        QunSkillState::LiyuPickCard { .. }
        | QunSkillState::LiyuAfterPick { .. }
        | QunSkillState::LijianStartDuel { .. }
        | QunSkillState::LeijiAfterJudge { .. }
        | QunSkillState::LuanwuNextSeat { .. }
        | QunSkillState::LuanwuAwaitSlash { .. } => Err(ActionError::NoActivePrompt),
    }
}

pub(crate) fn apply_skill_action<S: EventSink>(
    state: &mut GameState,
    owner: Seat,
    skill_state: QunSkillState,
    action: Action,
    sink: &mut S,
) {
    match skill_state {
        QunSkillState::LiyuSelectDuelTarget { .. } => liyu_apply(state, owner, action, sink),
        QunSkillState::LeijiSelectTarget => leiji_apply(state, owner, action),
        QunSkillState::LuanwuSelectTarget {
            order,
            cursor,
            responder,
        } => luanwu_apply(state, owner, order, cursor, responder, action),
        QunSkillState::LiyuPickCard { .. }
        | QunSkillState::LiyuAfterPick { .. }
        | QunSkillState::LijianStartDuel { .. }
        | QunSkillState::LeijiAfterJudge { .. }
        | QunSkillState::LuanwuNextSeat { .. }
        | QunSkillState::LuanwuAwaitSlash { .. } => {
            state.stack.pop();
        }
    }
}

pub(crate) fn on_skill_action_return<S: EventSink>(
    state: &mut GameState,
    parent_idx: usize,
    owner: Seat,
    skill_state: QunSkillState,
    ret: FrameReturn,
    sink: &mut S,
) {
    match (skill_state, ret) {
        (QunSkillState::LiyuAfterPick { injured, .. }, FrameReturn::ZonePicked(picked)) => {
            state.stack.as_mut_slice()[parent_idx].frame =
                Frame::SkillAction(SkillActionFrame::new(
                    owner,
                    SkillActionState::Qun(QunSkillState::LiyuAfterPick { injured, picked }),
                ));
        }
        (QunSkillState::LeijiAfterJudge { target, .. }, FrameReturn::Judge(result)) => {
            state.stack.as_mut_slice()[parent_idx].frame =
                Frame::SkillAction(SkillActionFrame::new(
                    owner,
                    SkillActionState::Qun(QunSkillState::LeijiAfterJudge {
                        target,
                        is_spade: result.is_some_and(|r| r.suit == Suit::Spade),
                    }),
                ));
        }
        (
            QunSkillState::LuanwuAwaitSlash {
                order,
                cursor,
                responder,
                victim,
            },
            FrameReturn::CardResponse(response),
        ) => {
            state.stack.as_mut_slice()[parent_idx].frame =
                Frame::SkillAction(SkillActionFrame::new(
                    owner,
                    SkillActionState::Qun(QunSkillState::LuanwuNextSeat { order, cursor }),
                ));
            if state.players[responder.index()].alive {
                if let Some(play) = response
                    && state.players[victim.index()].alive
                {
                    push_slash(state, responder, play, &[victim], false, false, 1, sink);
                } else {
                    push_lose_hp(state, responder, 1);
                }
            }
        }
        _ => {}
    }
}

// =============================================================================
// 标华佗: 【青囊】(`Qingnang`)
// =============================================================================

fn can_use_qingnang(state: &GameState, seat: Seat) -> bool {
    seat_has_active_skill(state, seat, SkillId::Qingnang)
        && !is_phase_once_used(state, seat, SkillId::Qingnang)
        && !state.zones.hand(seat).is_empty()
        && alive_seats_in_order(state, seat).iter().any(|&t| {
            let p = &state.players[t.index()];
            p.hp < p.max_hp
        })
}

fn qingnang_validate_active(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Result<(), ActionError> {
    if option.is_some()
        || !seat_has_active_skill(state, actor, SkillId::Qingnang)
        || is_phase_once_used(state, actor, SkillId::Qingnang)
    {
        return Err(ActionError::InvalidSkillChoice(SkillId::Qingnang));
    }
    if cards.len() != 1 {
        return Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: 1,
            actual: cards.len() as u8,
        });
    }
    if state.zones.zone_of(cards[0]) != Zone::Hand(actor) {
        return Err(ActionError::InvalidCardSelection(format!(
            "Qingnang requires a Hand card, got {:?}",
            cards[0]
        )));
    }
    if targets.len() != 1 {
        return Err(ActionError::InvalidTargetSelection(
            "Qingnang requires exactly 1 wounded target".into(),
        ));
    }
    let target = targets[0];
    let tp = &state.players[target.index()];
    if !tp.alive || tp.hp >= tp.max_hp {
        return Err(ActionError::InvalidTargetSelection(format!(
            "{target:?} is not an alive wounded Qingnang target"
        )));
    }
    Ok(())
}

fn qingnang_apply_active<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    sink: &mut S,
) -> bool {
    let card_id = cards[0];
    let target = targets[0];
    mark_phase_once_used(state, actor, SkillId::Qingnang);
    sink.emit(GameEvent::SkillTriggered {
        seat: actor,
        skill_id: SkillId::Qingnang,
        timing: Timing::PhasePlayStart,
    });
    // LIFO: push Heal first (runs second), then Discard (runs first).
    state
        .stack
        .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
            actor,
            target,
            kind: BasicEffectKind::Heal { amount: 1 },
            cards: FixedVec::new(),
            card_play: CardPlay::default(),
            from_hand: false,
        })));
    push_move_cards(
        state,
        &[(card_id, Zone::DiscardPile, None)],
        MoveReason::Discard,
        Some(actor),
    );
    true
}

fn qingnang_enumerate_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if !can_use_qingnang(state, seat) {
        return;
    }
    let mut added = 0usize;
    'qn: for &card_id in state.zones.hand(seat) {
        for &target in alive_seats_in_order(state, seat).iter() {
            let p = &state.players[target.index()];
            if p.hp < p.max_hp {
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Qingnang,
                    cards: vec![card_id],
                    targets: vec![target],
                    option: None,
                });
                added += 1;
                if added >= 16 {
                    break 'qn;
                }
            }
        }
    }
}

// =============================================================================
// 界吕布: 【利驭】(`Liyu`)
// =============================================================================

fn liyu_duel_eligible_targets(state: &GameState, owner: Seat, injured: Seat) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    let virtual_duel = CardPlay::from_virtual(CardKind::Duel, &[], Some(SkillId::Liyu));
    for &s in alive_seats_in_order(state, injured.next()).iter() {
        if s != owner && s != injured && is_valid_card_target(state, owner, &virtual_duel, s) {
            out.push(s);
        }
    }
    out
}

fn liyu_execute_trigger(state: &mut GameState, seat: Seat, subject_frame_idx: Option<u8>) {
    if let Some(dmg) = subject_damage_frame(state, subject_frame_idx)
        && state.players[dmg.target.index()].alive
        && seat_has_pickable_card(
            state,
            seat,
            dmg.target,
            ZoneFilter::ALL_AREAS,
            MoveReason::Obtain,
        )
    {
        push_skill_action(
            state,
            SkillActionFrame::new(
                seat,
                SkillActionState::Qun(QunSkillState::LiyuPickCard {
                    injured: dmg.target,
                }),
            ),
        );
    }
}

fn liyu_step_pick_card(state: &mut GameState, owner: Seat, injured: Seat) -> bool {
    if !state.players[owner.index()].alive
        || !state.players[injured.index()].alive
        || !seat_has_pickable_card(
            state,
            owner,
            injured,
            ZoneFilter::ALL_AREAS,
            MoveReason::Obtain,
        )
    {
        state.stack.pop();
        return false;
    }
    replace_top_skill_action(
        state,
        SkillActionFrame::new(
            owner,
            SkillActionState::Qun(QunSkillState::LiyuAfterPick {
                injured,
                picked: None,
            }),
        ),
    );
    push_choose_zone_card(
        state,
        ChooseZoneRequest {
            allow_hand: true,
            allow_equip: true,
            allow_judge: true,
            reason: ChooseZoneReason::Liyu,
            ..ChooseZoneRequest::new(owner, injured, Zone::Hand(owner), MoveReason::Obtain)
        },
    );
    false
}

fn liyu_step_after_pick<S: EventSink>(
    state: &mut GameState,
    owner: Seat,
    injured: Seat,
    picked: Option<CardId>,
    sink: &mut S,
) -> bool {
    let Some(picked) = picked else {
        state.stack.pop();
        return false;
    };
    if card_def(picked).kind.category() != CardCategory::Equipment {
        state.stack.pop();
        if state.players[injured.index()].alive {
            push_draw_cards(state, injured, 1, sink);
        }
        return false;
    }
    if !state.players[owner.index()].alive || !state.players[injured.index()].alive {
        state.stack.pop();
        return false;
    }
    let eligible = liyu_duel_eligible_targets(state, owner, injured);
    if eligible.is_empty() {
        state.stack.pop();
        return false;
    }
    replace_top_skill_action(
        state,
        SkillActionFrame::new(
            owner,
            SkillActionState::Qun(QunSkillState::LiyuSelectDuelTarget { injured }),
        ),
    );
    state.open_decision(injured);
    true
}

fn liyu_step_select_duel_target(state: &mut GameState, owner: Seat, injured: Seat) -> bool {
    let eligible = liyu_duel_eligible_targets(state, owner, injured);
    if !state.players[owner.index()].alive
        || !state.players[injured.index()].alive
        || eligible.is_empty()
    {
        state.stack.pop();
        return false;
    }
    state.open_decision(injured);
    true
}

fn liyu_prompt(state: &GameState, owner: Seat, injured: Seat) -> PromptKind {
    let eligible = liyu_duel_eligible_targets(state, owner, injured);
    PromptKind::SelectTargets {
        min_count: 1,
        max_count: 1,
        allow_pass: false,
        eligible_targets: eligible.as_slice().to_vec(),
        reason: SelectTargetsReason::LiyuDuel,
    }
}

fn liyu_validate(
    state: &GameState,
    owner: Seat,
    injured: Seat,
    action: &Action,
) -> Result<(), ActionError> {
    let eligible = liyu_duel_eligible_targets(state, owner, injured);
    match action {
        Action::Pass => Err(ActionError::PassNotAllowed),
        Action::ConfirmTargets { targets } => {
            if targets.len() != 1 {
                return Err(ActionError::InvalidTargetSelection(
                    "Liyu requires exactly 1 third-party Duel target".into(),
                ));
            }
            if !eligible.contains(&targets[0]) {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{:?} is not a legal Liyu Duel target",
                    targets[0]
                )));
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn liyu_apply<S: EventSink>(state: &mut GameState, owner: Seat, action: Action, sink: &mut S) {
    state.stack.pop();
    if let Action::ConfirmTargets { targets } = action
        && let Some(&third) = targets.first()
        && state.players[owner.index()].alive
        && state.players[third.index()].alive
    {
        push_virtual_duel(state, owner, third, SkillId::Liyu, false, sink);
    }
}

// =============================================================================
// 界貂蝉: 【离间】(`Lijian`)
// =============================================================================

fn is_lijian_target_pair_valid(state: &GameState, actor: Seat, t1: Seat, t2: Seat) -> bool {
    if t1 == actor || t2 == actor || t1 == t2 {
        return false;
    }
    let p1 = &state.players[t1.index()];
    let p2 = &state.players[t2.index()];
    if !p1.alive || !p2.alive || p1.gender != Gender::Male || p2.gender != Gender::Male {
        return false;
    }
    let virtual_duel = CardPlay::from_virtual(CardKind::Duel, &[], Some(SkillId::Lijian));
    is_valid_card_target(state, t2, &virtual_duel, t1)
}

fn can_use_lijian(state: &GameState, seat: Seat) -> bool {
    if !seat_has_active_skill(state, seat, SkillId::Lijian)
        || is_phase_once_used(state, seat, SkillId::Lijian)
        || !seat_has_pickable_card(
            state,
            seat,
            seat,
            ZoneFilter::HAND_AND_EQUIP,
            MoveReason::Discard,
        )
    {
        return false;
    }
    let alive = alive_seats_in_order(state, seat.next());
    for &t1 in alive.iter() {
        for &t2 in alive.iter() {
            if is_lijian_target_pair_valid(state, seat, t1, t2) {
                return true;
            }
        }
    }
    false
}

fn lijian_validate_active(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Result<(), ActionError> {
    if option.is_some()
        || !seat_has_active_skill(state, actor, SkillId::Lijian)
        || is_phase_once_used(state, actor, SkillId::Lijian)
    {
        return Err(ActionError::InvalidSkillChoice(SkillId::Lijian));
    }
    if cards.len() != 1 {
        return Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: 1,
            actual: cards.len() as u8,
        });
    }
    let zone_ok = match state.zones.zone_of(cards[0]) {
        Zone::Hand(s) | Zone::EquipmentZone(s, _) => s == actor,
        _ => false,
    };
    if !zone_ok {
        return Err(ActionError::InvalidCardSelection(format!(
            "Lijian requires a Hand or EquipmentZone card, got {:?}",
            cards[0]
        )));
    }
    if targets.len() != 2 {
        return Err(ActionError::InvalidTargetSelection(
            "Lijian requires 2 ordered male targets [t1_defender, t2_duel_user]".into(),
        ));
    }
    if !is_lijian_target_pair_valid(state, actor, targets[0], targets[1]) {
        return Err(ActionError::InvalidTargetSelection(format!(
            "invalid Lijian target pair ({:?}, {:?})",
            targets[0], targets[1]
        )));
    }
    Ok(())
}

fn lijian_apply_active<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    sink: &mut S,
) -> bool {
    let card_id = cards[0];
    let t1 = targets[0];
    let t2 = targets[1];
    mark_phase_once_used(state, actor, SkillId::Lijian);
    sink.emit(GameEvent::SkillTriggered {
        seat: actor,
        skill_id: SkillId::Lijian,
        timing: Timing::PhasePlayStart,
    });
    // LIFO: push SkillAction(Lijian) first (runs second, launches un-nullifiable Duel t2 -> t1),
    // then Discard cost card (runs first, allowing AfterCardsMove such as SilverLion/Xiaoji).
    push_skill_action(
        state,
        SkillActionFrame::new(
            actor,
            SkillActionState::Qun(QunSkillState::LijianStartDuel {
                defender: t1,
                duel_user: t2,
            }),
        ),
    );
    push_move_cards(
        state,
        &[(card_id, Zone::DiscardPile, None)],
        MoveReason::Discard,
        Some(actor),
    );
    true
}

fn lijian_enumerate_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if !can_use_lijian(state, seat) {
        return;
    }
    let mut cost_cards: FixedVec<CardId, 16> = FixedVec::new();
    for &c in state.zones.hand(seat) {
        if !cost_cards.try_push(c) {
            break;
        }
    }
    for slot in EquipSlot::ALL {
        if let Some(c) = state.zones.equip(seat, slot)
            && !cost_cards.try_push(c)
        {
            break;
        }
    }
    let alive = alive_seats_in_order(state, seat.next());
    let mut added = 0usize;
    'lj: for &card_id in cost_cards.iter() {
        for &t1 in alive.iter() {
            for &t2 in alive.iter() {
                if is_lijian_target_pair_valid(state, seat, t1, t2) {
                    out.push(Action::UseActiveSkill {
                        skill_id: SkillId::Lijian,
                        cards: vec![card_id],
                        targets: vec![t1, t2],
                        option: None,
                    });
                    added += 1;
                    if added >= 16 {
                        break 'lj;
                    }
                }
            }
        }
    }
}

fn lijian_step<S: EventSink>(
    state: &mut GameState,
    defender: Seat,
    duel_user: Seat,
    sink: &mut S,
) -> bool {
    state.stack.pop();
    if state.players[defender.index()].alive && state.players[duel_user.index()].alive {
        push_virtual_duel(state, duel_user, defender, SkillId::Lijian, true, sink);
    }
    false
}

// =============================================================================
// 张角: 【雷击】(`Leiji`) & 【黄天】(`Huangtian`)
// =============================================================================

fn leiji_step_select_target(state: &mut GameState, owner: Seat) -> bool {
    if !state.players[owner.index()].alive {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn leiji_step_after_judge(
    state: &mut GameState,
    owner: Seat,
    target: Seat,
    is_spade: bool,
) -> bool {
    state.stack.pop();
    if is_spade && state.players[target.index()].alive {
        push_damage(
            state,
            Some(owner),
            target,
            2,
            DamageElement::Thunder,
            false,
            None,
        );
    }
    false
}

fn leiji_prompt(state: &GameState, owner: Seat) -> PromptKind {
    PromptKind::SelectTargets {
        min_count: 1,
        max_count: 1,
        allow_pass: false,
        eligible_targets: alive_seats_in_order(state, owner).as_slice().to_vec(),
        reason: SelectTargetsReason::Leiji,
    }
}

fn leiji_validate(state: &GameState, action: &Action) -> Result<(), ActionError> {
    match action {
        Action::Pass => Err(ActionError::PassNotAllowed),
        Action::ConfirmTargets { targets } => {
            if targets.len() != 1 {
                return Err(ActionError::InvalidTargetSelection(
                    "Leiji requires exactly 1 alive target".into(),
                ));
            }
            if !state.players[targets[0].index()].alive {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{:?} is not alive for Leiji",
                    targets[0]
                )));
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn leiji_apply(state: &mut GameState, owner: Seat, action: Action) {
    if let Action::ConfirmTargets { targets } = action
        && let Some(&target) = targets.first()
    {
        replace_top_skill_action(
            state,
            SkillActionFrame::new(
                owner,
                SkillActionState::Qun(QunSkillState::LeijiAfterJudge {
                    target,
                    is_spade: false,
                }),
            ),
        );
        push_judge(state, target);
    } else {
        state.stack.pop();
    }
}

fn huangtian_lord_target(state: &GameState, actor: Seat) -> Option<Seat> {
    let p = &state.players[actor.index()];
    if !p.alive || p.kingdom != Kingdom::Qun || is_phase_once_used(state, actor, SkillId::Huangtian)
    {
        return None;
    }
    find_lord_with_skill(state, SkillId::Huangtian).filter(|&lord| lord != actor)
}

#[inline]
fn is_huangtian_card_eligible(state: &GameState, actor: Seat, card_id: CardId) -> bool {
    state.zones.zone_of(card_id) == Zone::Hand(actor)
        && matches!(card_def(card_id).kind, CardKind::Jink | CardKind::Lightning)
}

fn can_use_huangtian(state: &GameState, seat: Seat) -> bool {
    huangtian_lord_target(state, seat).is_some()
        && state
            .zones
            .hand(seat)
            .iter()
            .any(|&c| is_huangtian_card_eligible(state, seat, c))
}

fn huangtian_validate_active(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Result<(), ActionError> {
    if option.is_some() {
        return Err(ActionError::InvalidSkillChoice(SkillId::Huangtian));
    }
    let Some(lord) = huangtian_lord_target(state, actor) else {
        return Err(ActionError::InvalidSkillChoice(SkillId::Huangtian));
    };
    if cards.len() != 1 {
        return Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: 1,
            actual: cards.len() as u8,
        });
    }
    if !is_huangtian_card_eligible(state, actor, cards[0]) {
        return Err(ActionError::InvalidCardSelection(format!(
            "Huangtian requires a Hand Jink or Lightning, got {:?}",
            cards[0]
        )));
    }
    if !(targets.is_empty() || targets == [lord]) {
        return Err(ActionError::InvalidTargetSelection(format!(
            "Huangtian target must be Lord Zhangjiao ({lord:?})"
        )));
    }
    Ok(())
}

fn huangtian_apply_active<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    cards: &[CardId],
    sink: &mut S,
) -> bool {
    let Some(lord) = huangtian_lord_target(state, actor) else {
        return false;
    };
    let card_id = cards[0];
    let def = card_def(card_id);
    mark_phase_once_used(state, actor, SkillId::Huangtian);
    sink.emit(GameEvent::SkillTriggered {
        seat: actor,
        skill_id: SkillId::Huangtian,
        timing: Timing::PhasePlayStart,
    });
    sink.emit(GameEvent::CardShown {
        seat: actor,
        card_id,
        suit: def.suit,
        rank: def.rank,
    });
    push_move_cards(
        state,
        &[(card_id, Zone::Hand(lord), None)],
        MoveReason::Obtain,
        Some(actor),
    );
    true
}

fn huangtian_enumerate_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    let Some(lord) = huangtian_lord_target(state, seat) else {
        return;
    };
    let mut added = 0usize;
    for &card_id in state.zones.hand(seat) {
        if is_huangtian_card_eligible(state, seat, card_id) {
            out.push(Action::UseActiveSkill {
                skill_id: SkillId::Huangtian,
                cards: vec![card_id],
                targets: vec![lord],
                option: None,
            });
            added += 1;
            if added >= 16 {
                break;
            }
        }
    }
}

// =============================================================================
// 贾诩: 【乱武】(`Luanwu`)
// =============================================================================

fn can_use_luanwu(state: &GameState, seat: Seat) -> bool {
    seat_has_active_skill(state, seat, SkillId::Luanwu)
        && (0..SEAT_COUNT).any(|s| Seat(s) != seat && state.players[usize::from(s)].alive)
}

/// Nearest legal Slash targets for `responder` during `Luanwu`:
/// 1. Compute `min_dist` over ALL other alive seats (ignoring weapon attack range).
/// 2. Keep seats at `distance == Some(min_dist)` that are NOT immune to Slash (e.g. Kongcheng).
///    If the sole nearest seat(s) are immune, returns empty (responder must `LoseHp` 1).
fn luanwu_nearest_legal_targets(state: &GameState, responder: Seat) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    if !state.players[responder.index()].alive
        || slash_limit_modifier(state, responder) == SlashLimitMod::Banned
    {
        return out;
    }
    let mut min_dist: Option<u8> = None;
    for s in 0..SEAT_COUNT {
        let other = Seat(s);
        if other == responder || !state.players[other.index()].alive {
            continue;
        }
        if let Some(d) = distance(state, responder, other) {
            min_dist = Some(match min_dist {
                Some(cur) => cur.min(d),
                None => d,
            });
        }
    }
    let Some(min_d) = min_dist else {
        return out;
    };
    let dummy_slash = CardPlay::from_virtual(CardKind::Slash, &[], None);
    for &other in alive_seats_in_order(state, responder.next()).iter() {
        if other != responder
            && distance(state, responder, other) == Some(min_d)
            && !crate::engine::skills::is_card_target_immune(state, responder, &dummy_slash, other)
        {
            out.push(other);
        }
    }
    out
}

fn luanwu_validate_active(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Result<(), ActionError> {
    if option.is_some() || !can_use_luanwu(state, actor) {
        return Err(ActionError::InvalidSkillChoice(SkillId::Luanwu));
    }
    if !cards.is_empty() {
        return Err(ActionError::CardCountOutOfRange {
            min: 0,
            max: 0,
            actual: cards.len() as u8,
        });
    }
    if !targets.is_empty() {
        return Err(ActionError::InvalidTargetSelection(
            "Luanwu automatically targets all other alive seats in Seat Order".into(),
        ));
    }
    Ok(())
}

fn luanwu_apply_active<S: EventSink>(state: &mut GameState, actor: Seat, sink: &mut S) -> bool {
    mark_limited_skill_used(state, actor, SkillId::Luanwu);
    sink.emit(GameEvent::SkillTriggered {
        seat: actor,
        skill_id: SkillId::Luanwu,
        timing: Timing::PhasePlayStart,
    });
    let mut order = FixedVec::<Seat, 8>::new();
    for &s in alive_seats_in_order(state, actor.next()).iter() {
        if s != actor {
            order.push(s);
        }
    }
    push_skill_action(
        state,
        SkillActionFrame::new(
            actor,
            SkillActionState::Qun(QunSkillState::LuanwuNextSeat { order, cursor: 0 }),
        ),
    );
    true
}

fn luanwu_step_next_seat(
    state: &mut GameState,
    owner: Seat,
    order: FixedVec<Seat, 8>,
    cursor: u8,
) -> bool {
    let mut idx = usize::from(cursor);
    while idx < order.len() {
        let responder = order.as_slice()[idx];
        if state.players[responder.index()].alive {
            break;
        }
        idx += 1;
    }
    if idx >= order.len() {
        state.stack.pop();
        return false;
    }
    let responder = order.as_slice()[idx];
    let next_cursor = (idx + 1) as u8;
    let eligible = luanwu_nearest_legal_targets(state, responder);
    if eligible.is_empty() {
        replace_top_skill_action(
            state,
            SkillActionFrame::new(
                owner,
                SkillActionState::Qun(QunSkillState::LuanwuNextSeat {
                    order,
                    cursor: next_cursor,
                }),
            ),
        );
        push_lose_hp(state, responder, 1);
        return false;
    }
    replace_top_skill_action(
        state,
        SkillActionFrame::new(
            owner,
            SkillActionState::Qun(QunSkillState::LuanwuSelectTarget {
                order,
                cursor: next_cursor,
                responder,
            }),
        ),
    );
    state.open_decision(responder);
    true
}

fn luanwu_step_select_target(
    state: &mut GameState,
    owner: Seat,
    order: FixedVec<Seat, 8>,
    cursor: u8,
    responder: Seat,
) -> bool {
    if !state.players[responder.index()].alive {
        replace_top_skill_action(
            state,
            SkillActionFrame::new(
                owner,
                SkillActionState::Qun(QunSkillState::LuanwuNextSeat { order, cursor }),
            ),
        );
        return false;
    }
    if luanwu_nearest_legal_targets(state, responder).is_empty() {
        replace_top_skill_action(
            state,
            SkillActionFrame::new(
                owner,
                SkillActionState::Qun(QunSkillState::LuanwuNextSeat { order, cursor }),
            ),
        );
        push_lose_hp(state, responder, 1);
        return false;
    }
    state.open_decision(responder);
    true
}

fn luanwu_prompt(state: &GameState, responder: Seat) -> PromptKind {
    let eligible = luanwu_nearest_legal_targets(state, responder);
    PromptKind::SelectTargets {
        min_count: 1,
        max_count: 1,
        allow_pass: true,
        eligible_targets: eligible.as_slice().to_vec(),
        reason: SelectTargetsReason::LuanwuSlash,
    }
}

fn luanwu_validate(state: &GameState, responder: Seat, action: &Action) -> Result<(), ActionError> {
    let eligible = luanwu_nearest_legal_targets(state, responder);
    match action {
        Action::Pass => Ok(()),
        Action::ConfirmTargets { targets } => {
            if targets.len() != 1 {
                return Err(ActionError::InvalidTargetSelection(
                    "Luanwu requires 1 nearest Slash target".into(),
                ));
            }
            if !eligible.contains(&targets[0]) {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{:?} is not a nearest legal Luanwu Slash target",
                    targets[0]
                )));
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn luanwu_apply(
    state: &mut GameState,
    owner: Seat,
    order: FixedVec<Seat, 8>,
    cursor: u8,
    responder: Seat,
    action: Action,
) {
    match action {
        Action::Pass => {
            replace_top_skill_action(
                state,
                SkillActionFrame::new(
                    owner,
                    SkillActionState::Qun(QunSkillState::LuanwuNextSeat { order, cursor }),
                ),
            );
            if state.players[responder.index()].alive {
                push_lose_hp(state, responder, 1);
            }
        }
        Action::ConfirmTargets { targets } => {
            if let Some(&victim) = targets.first()
                && state.players[responder.index()].alive
                && state.players[victim.index()].alive
            {
                replace_top_skill_action(
                    state,
                    SkillActionFrame::new(
                        owner,
                        SkillActionState::Qun(QunSkillState::LuanwuAwaitSlash {
                            order,
                            cursor,
                            responder,
                            victim,
                        }),
                    ),
                );
                push_request_card(
                    state,
                    CardRequest {
                        responder,
                        card_kind: RequestCardKind::Slash,
                        respond_kind: RespondKind::Use,
                        source_seat: Some(owner),
                        target_seat: Some(victim),
                        ignore_armor: false,
                        auto_consume: false,
                        allow_lord_chain: true,
                    },
                );
            } else {
                replace_top_skill_action(
                    state,
                    SkillActionFrame::new(
                        owner,
                        SkillActionState::Qun(QunSkillState::LuanwuNextSeat { order, cursor }),
                    ),
                );
            }
        }
        _ => {
            state.stack.pop();
        }
    }
}
