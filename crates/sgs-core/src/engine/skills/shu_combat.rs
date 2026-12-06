//! Shu combat 5 generals (9 skills):
//! - 界刘备 (`Rende`, `Jijiang`)
//! - 界关羽 (`Wusheng` [VIRTUAL_CONVERSIONS / passive], `Yijue`)
//! - 界张飞 (`Paoxiao` [passive])
//! - 界赵云 (`Longdan` [VIRTUAL_CONVERSIONS], `Yajiao`)
//! - 界马超 (`Mashu` [passive], `Tieqi`)

use crate::deck::card_def;
use crate::engine::judge::push_judge;
use crate::engine::movement::{
    push_move_cards, push_move_cards_to_draw_top, reshuffle_discard_into_draw_pile,
};
use crate::engine::skills::{
    is_hand_or_equip, is_phase_once_used, mark_phase_once_used, push_skill_action,
    seat_has_active_skill, subject_frame, subject_slash_frame, subject_slash_frame_mut,
};
use crate::engine::{FrameReturn, combat, equip, request_card};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, ChooseOptionReason, PromptKind, PromptOption, RespondKind,
    SelectCardsReason, SelectTargetsReason, SkillSource, UsableSkillHint,
};
use crate::queries::{
    ZoneFilter, alive_seats_in_order, can_use_slash_in_play_phase, in_attack_range,
    is_valid_card_target, seat_has_pickable_card,
};
use crate::skills::{SkillId, Timing};
use crate::state::{
    Frame, GameState, MOVE_BATCH_MAX_CARDS, RequestCardFrame, RequestCardKind, ShuCombatSkillState,
    SkillActionFrame, SkillActionState,
};
use crate::types::{
    CardCategory, CardColor, CardId, CardKind, CardPlay, EquipSlot, FixedVec, Kingdom, MoveReason,
    SEAT_COUNT, Seat, Suit, Zone,
};

// =============================================================================
// Shared Shu Combat Helpers
// =============================================================================

fn validate_slash_targets(
    state: &GameState,
    actor: Seat,
    play: &CardPlay,
    targets: &[Seat],
) -> Result<(), ActionError> {
    if !can_use_slash_in_play_phase(state, actor) {
        return Err(ActionError::InvalidCardSelection(
            "Slash quota exhausted in PlayPhase".into(),
        ));
    }
    let max = equip::slash_max_targets(state, actor, play);
    if targets.is_empty() || targets.len() > max {
        return Err(ActionError::InvalidTargetSelection(format!(
            "Slash requires 1..={max} target(s), got {}",
            targets.len()
        )));
    }
    for (i, &t) in targets.iter().enumerate() {
        if targets[..i].contains(&t) {
            return Err(ActionError::InvalidTargetSelection(format!(
                "duplicate target {t:?} for Slash"
            )));
        }
        if !is_valid_card_target(state, actor, play, t) {
            return Err(ActionError::InvalidTargetSelection(format!(
                "{t:?} is not a valid Slash target for {actor:?}"
            )));
        }
    }
    Ok(())
}

fn has_other_alive_shu(state: &GameState, seat: Seat) -> bool {
    (0..SEAT_COUNT).any(|s| {
        let other = Seat(s);
        other != seat
            && state.players[other.index()].alive
            && state.players[other.index()].kingdom == Kingdom::Shu
    })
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
        (SkillId::Tieqi, Timing::TargetSpecified) => subject_slash_frame(state, subject_frame_idx)
            .is_some_and(|slash| {
                slash.user == seat
                    && slash
                        .targets
                        .get(usize::from(slash.target_idx))
                        .is_some_and(|&t| state.players[t.index()].alive)
            }),
        (SkillId::Yajiao, Timing::CardUsing | Timing::CardResponded) => {
            yajiao_subject_card_kind(state, seat, subject_frame_idx).is_some()
                && (!state.zones.draw_pile().is_empty() || !state.zones.discard_pile().is_empty())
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
        (SkillId::Tieqi, Timing::TargetSpecified) => {
            tieqi_execute_trigger(state, seat, subject_frame_idx);
        }
        (SkillId::Yajiao, Timing::CardUsing | Timing::CardResponded) => {
            yajiao_execute_trigger(state, seat, subject_frame_idx, sink);
        }
        _ => {}
    }
}

pub(crate) fn lord_chain_skill_for_request(
    state: &GameState,
    frame: &RequestCardFrame,
) -> Option<(SkillId, Kingdom)> {
    let lord = frame.responder;
    if !seat_has_active_skill(state, lord, SkillId::Jijiang) {
        return None;
    }
    has_other_alive_shu(state, lord).then_some((SkillId::Jijiang, Kingdom::Shu))
}

pub(crate) fn collect_active_skill_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    if seat_has_active_skill(state, seat, SkillId::Rende)
        && !state.zones.hand(seat).is_empty()
        && alive_seats_in_order(state, seat).iter().any(|&t| {
            t != seat && (state.players[seat.index()].rende_given_targets_mask & (1u8 << t.0)) == 0
        })
    {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Rende,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if seat_has_active_skill(state, seat, SkillId::Jijiang)
        && !state.players[seat.index()].jijiang_locked_in_play
        && can_use_slash_in_play_phase(state, seat)
        && has_other_alive_shu(state, seat)
    {
        let play = CardPlay::from_virtual(CardKind::Slash, &[], Some(SkillId::Jijiang));
        if alive_seats_in_order(state, seat)
            .iter()
            .any(|&t| is_valid_card_target(state, seat, &play, t))
        {
            hints.push(UsableSkillHint {
                skill_id: SkillId::Jijiang,
                source: SkillSource::General,
                equip_slot: None,
            });
        }
    }
    if seat_has_active_skill(state, seat, SkillId::Yijue)
        && !is_phase_once_used(state, seat, SkillId::Yijue)
        && seat_has_pickable_card(
            state,
            seat,
            seat,
            ZoneFilter::HAND_AND_EQUIP,
            MoveReason::Discard,
        )
        && alive_seats_in_order(state, seat)
            .iter()
            .any(|&t| t != seat && !state.zones.hand(t).is_empty())
    {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Yijue,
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
        SkillId::Rende => Some(rende_validate_active(state, actor, cards, targets, option)),
        SkillId::Jijiang => Some((|| {
            if !seat_has_active_skill(state, actor, SkillId::Jijiang)
                || state.players[actor.index()].jijiang_locked_in_play
                || !has_other_alive_shu(state, actor)
                || option.is_some()
            {
                return Err(ActionError::InvalidSkillChoice(SkillId::Jijiang));
            }
            if !cards.is_empty() {
                return Err(ActionError::CardCountOutOfRange {
                    min: 0,
                    max: 0,
                    actual: cards.len() as u8,
                });
            }
            let play = CardPlay::from_virtual(CardKind::Slash, &[], Some(SkillId::Jijiang));
            validate_slash_targets(state, actor, &play, targets)
        })()),
        SkillId::Yijue => Some(yijue_validate_active(state, actor, cards, targets, option)),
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
        SkillId::Rende => rende_apply_active(state, actor, cards, targets, sink),
        SkillId::Jijiang => {
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Jijiang,
                timing: Timing::CardUsing,
            });
            request_card::push_lord_chain(
                state,
                SkillId::Jijiang,
                actor,
                Kingdom::Shu,
                RequestCardKind::Slash,
                RespondKind::Respond,
                Some(actor),
                targets.first().copied(),
                true,
                targets,
            );
            true
        }
        SkillId::Yijue => yijue_apply_active(state, actor, cards, targets, sink),
        _ => false,
    }
}

pub(crate) fn enumerate_active_skill_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    rende_enumerate_actions(state, seat, out);
    if seat_has_active_skill(state, seat, SkillId::Jijiang)
        && !state.players[seat.index()].jijiang_locked_in_play
        && can_use_slash_in_play_phase(state, seat)
        && has_other_alive_shu(state, seat)
    {
        let play = CardPlay::from_virtual(CardKind::Slash, &[], Some(SkillId::Jijiang));
        let mut added = 0usize;
        for &t in alive_seats_in_order(state, seat).iter() {
            if is_valid_card_target(state, seat, &play, t) {
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Jijiang,
                    cards: Vec::new(),
                    targets: vec![t],
                    option: None,
                });
                added += 1;
                if added >= 16 {
                    break;
                }
            }
        }
    }
    yijue_enumerate_actions(state, seat, out);
}

pub(crate) fn step_skill_action(
    state: &mut GameState,
    owner: Seat,
    skill_state: ShuCombatSkillState,
) -> bool {
    match skill_state {
        ShuCombatSkillState::RendeChooseBasic => rende_step_choose_basic(state, owner),
        ShuCombatSkillState::RendeSelectSlashTarget { slash_kind } => {
            rende_step_select_slash_target(state, owner, slash_kind)
        }
        ShuCombatSkillState::YijueAwaitShow { target } => {
            yijue_step_await_show(state, owner, target)
        }
        ShuCombatSkillState::YijueCheckHeal { target } => {
            yijue_step_check_heal(state, owner, target)
        }
        ShuCombatSkillState::YajiaoSameGive { card } => yajiao_step_same_give(state, owner, card),
        ShuCombatSkillState::YajiaoDiffChoice { card } => {
            yajiao_step_diff_choice(state, owner, card)
        }
        ShuCombatSkillState::TieqiAwaitDiscard {
            target,
            suit,
            slash_frame_idx,
        } => tieqi_step_await_discard(state, target, suit, slash_frame_idx),
        ShuCombatSkillState::TieqiAwaitJudge { .. } | ShuCombatSkillState::TieqiDone => {
            state.stack.pop();
            false
        }
    }
}

pub(crate) fn skill_action_prompt(
    state: &GameState,
    owner: Seat,
    skill_state: &ShuCombatSkillState,
) -> Option<PromptKind> {
    match skill_state {
        ShuCombatSkillState::RendeChooseBasic => Some(rende_prompt_choose_basic(state, owner)),
        ShuCombatSkillState::RendeSelectSlashTarget { slash_kind } => {
            Some(rende_prompt_select_slash_target(state, owner, *slash_kind))
        }
        ShuCombatSkillState::YijueAwaitShow { target } => {
            Some(yijue_prompt_await_show(state, *target))
        }
        ShuCombatSkillState::YijueCheckHeal { .. } => Some(yijue_prompt_check_heal()),
        ShuCombatSkillState::YajiaoSameGive { .. } => Some(yajiao_prompt_same_give(state, owner)),
        ShuCombatSkillState::YajiaoDiffChoice { .. } => Some(yajiao_prompt_diff_choice()),
        ShuCombatSkillState::TieqiAwaitDiscard { target, suit, .. } => {
            Some(tieqi_prompt(state, *target, *suit))
        }
        ShuCombatSkillState::TieqiAwaitJudge { .. } | ShuCombatSkillState::TieqiDone => None,
    }
}

pub(crate) fn skill_action_prompt_label(skill_state: &ShuCombatSkillState) -> Option<&'static str> {
    match skill_state {
        ShuCombatSkillState::RendeChooseBasic
        | ShuCombatSkillState::YijueCheckHeal { .. }
        | ShuCombatSkillState::YajiaoDiffChoice { .. } => Some("ChooseOption"),
        ShuCombatSkillState::RendeSelectSlashTarget { .. }
        | ShuCombatSkillState::YajiaoSameGive { .. } => Some("SelectTargets"),
        ShuCombatSkillState::YijueAwaitShow { .. }
        | ShuCombatSkillState::TieqiAwaitDiscard { .. } => Some("SelectCards"),
        ShuCombatSkillState::TieqiAwaitJudge { .. } | ShuCombatSkillState::TieqiDone => None,
    }
}

pub(crate) fn validate_skill_action(
    state: &GameState,
    owner: Seat,
    skill_state: &ShuCombatSkillState,
    action: &Action,
) -> Result<(), ActionError> {
    match skill_state {
        ShuCombatSkillState::RendeChooseBasic => rende_validate_choose_basic(state, owner, action),
        ShuCombatSkillState::RendeSelectSlashTarget { slash_kind } => {
            rende_validate_select_slash_target(state, owner, *slash_kind, action)
        }
        ShuCombatSkillState::YijueAwaitShow { target } => {
            yijue_validate_await_show(state, *target, action)
        }
        ShuCombatSkillState::YijueCheckHeal { .. } => yijue_validate_check_heal(action),
        ShuCombatSkillState::YajiaoSameGive { .. } => {
            yajiao_validate_same_give(state, owner, action)
        }
        ShuCombatSkillState::YajiaoDiffChoice { .. } => yajiao_validate_diff_choice(action),
        ShuCombatSkillState::TieqiAwaitDiscard { target, suit, .. } => {
            tieqi_validate(state, *target, *suit, action)
        }
        ShuCombatSkillState::TieqiAwaitJudge { .. } | ShuCombatSkillState::TieqiDone => {
            Err(ActionError::NoActivePrompt)
        }
    }
}

pub(crate) fn apply_skill_action<S: EventSink>(
    state: &mut GameState,
    owner: Seat,
    skill_state: ShuCombatSkillState,
    action: Action,
    sink: &mut S,
) {
    state.stack.pop();
    match skill_state {
        ShuCombatSkillState::RendeChooseBasic => {
            rende_apply_choose_basic(state, owner, action, sink)
        }
        ShuCombatSkillState::RendeSelectSlashTarget { slash_kind } => {
            rende_apply_select_slash_target(state, owner, slash_kind, action, sink)
        }
        ShuCombatSkillState::YijueAwaitShow { target } => {
            yijue_apply_await_show(state, owner, target, action, sink)
        }
        ShuCombatSkillState::YijueCheckHeal { target } => {
            yijue_apply_check_heal(state, target, action, sink)
        }
        ShuCombatSkillState::YajiaoSameGive { card } => {
            yajiao_apply_same_give(state, owner, card, action)
        }
        ShuCombatSkillState::YajiaoDiffChoice { card } => {
            yajiao_apply_diff_choice(state, owner, card, action)
        }
        ShuCombatSkillState::TieqiAwaitDiscard {
            target,
            slash_frame_idx,
            ..
        } => tieqi_apply(state, target, slash_frame_idx, action),
        ShuCombatSkillState::TieqiAwaitJudge { .. } | ShuCombatSkillState::TieqiDone => {}
    }
}

pub(crate) fn on_skill_action_return(
    state: &mut GameState,
    parent_idx: usize,
    owner: Seat,
    skill_state: ShuCombatSkillState,
    ret: FrameReturn,
) {
    if let ShuCombatSkillState::TieqiAwaitJudge {
        target,
        slash_frame_idx,
    } = skill_state
        && let FrameReturn::Judge(judge_res) = ret
    {
        let next_state = match judge_res {
            Some(res) => ShuCombatSkillState::TieqiAwaitDiscard {
                target,
                suit: res.suit,
                slash_frame_idx,
            },
            None => ShuCombatSkillState::TieqiDone,
        };
        state.stack.as_mut_slice()[parent_idx].frame = Frame::SkillAction(SkillActionFrame::new(
            owner,
            SkillActionState::ShuCombat(next_state),
        ));
    }
}

pub(crate) fn cleanup_skill_action<S: EventSink>(
    state: &mut GameState,
    skill_state: ShuCombatSkillState,
    sink: &mut S,
) {
    if let ShuCombatSkillState::YajiaoSameGive { card }
    | ShuCombatSkillState::YajiaoDiffChoice { card } = skill_state
    {
        combat::cleanup_processing_cards_raw(state, &[card], sink);
    }
}

// =============================================================================
// 界刘备: 【仁德】(`Rende`)
// =============================================================================

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum RendeBasicOption {
    Slash,
    FireSlash,
    ThunderSlash,
    Peach,
    Alcohol,
    Pass,
}

impl RendeBasicOption {
    const ALL_PLAYABLE: [Self; 5] = [
        Self::Slash,
        Self::FireSlash,
        Self::ThunderSlash,
        Self::Peach,
        Self::Alcohol,
    ];

    const fn from_option_index(index: u8) -> Option<Self> {
        match index {
            0 => Some(Self::Slash),
            1 => Some(Self::FireSlash),
            2 => Some(Self::ThunderSlash),
            3 => Some(Self::Peach),
            4 => Some(Self::Alcohol),
            5 => Some(Self::Pass),
            _ => None,
        }
    }

    const fn option_index(self) -> u8 {
        match self {
            Self::Slash => 0,
            Self::FireSlash => 1,
            Self::ThunderSlash => 2,
            Self::Peach => 3,
            Self::Alcohol => 4,
            Self::Pass => 5,
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Slash => "slash",
            Self::FireSlash => "fire_slash",
            Self::ThunderSlash => "thunder_slash",
            Self::Peach => "peach",
            Self::Alcohol => "alcohol",
            Self::Pass => "pass",
        }
    }
}

fn rende_option_is_legal(state: &GameState, seat: Seat, option: RendeBasicOption) -> bool {
    let p = &state.players[seat.index()];
    if !p.alive {
        return false;
    }
    match option {
        RendeBasicOption::Slash => {
            can_use_slash_in_play_phase(state, seat)
                && !rende_slash_eligible_targets(state, seat, CardKind::Slash).is_empty()
        }
        RendeBasicOption::FireSlash => {
            can_use_slash_in_play_phase(state, seat)
                && !rende_slash_eligible_targets(state, seat, CardKind::FireSlash).is_empty()
        }
        RendeBasicOption::ThunderSlash => {
            can_use_slash_in_play_phase(state, seat)
                && !rende_slash_eligible_targets(state, seat, CardKind::ThunderSlash).is_empty()
        }
        RendeBasicOption::Peach => p.hp < p.max_hp,
        RendeBasicOption::Alcohol => p.alcohol_used_in_play < 1 && !p.drunk,
        RendeBasicOption::Pass => true,
    }
}

fn rende_has_any_legal_basic(state: &GameState, seat: Seat) -> bool {
    RendeBasicOption::ALL_PLAYABLE
        .iter()
        .any(|&opt| rende_option_is_legal(state, seat, opt))
}

fn rende_slash_eligible_targets(
    state: &GameState,
    owner: Seat,
    kind: CardKind,
) -> FixedVec<Seat, 8> {
    let play = CardPlay::from_virtual(kind, &[], Some(SkillId::Rende));
    let mut out = FixedVec::new();
    for &t in alive_seats_in_order(state, owner).iter() {
        if is_valid_card_target(state, owner, &play, t) {
            out.push(t);
        }
    }
    out
}

fn rende_validate_active(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Result<(), ActionError> {
    if !seat_has_active_skill(state, actor, SkillId::Rende) || option.is_some() {
        return Err(ActionError::InvalidSkillChoice(SkillId::Rende));
    }
    let hand_len = state.zones.hand(actor).len();
    if cards.is_empty() {
        return Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: hand_len.min(u8::MAX as usize) as u8,
            actual: 0,
        });
    }
    for (i, &c) in cards.iter().enumerate() {
        if cards[..i].contains(&c) {
            return Err(ActionError::DuplicateCard(c));
        }
        if state.zones.zone_of(c) != Zone::Hand(actor) {
            return Err(ActionError::InvalidCardSelection(format!(
                "Rende card {c:?} is not in {actor:?}'s hand"
            )));
        }
    }
    if targets.len() != 1 {
        return Err(ActionError::InvalidTargetSelection(
            "Rende requires exactly 1 target".into(),
        ));
    }
    let target = targets[0];
    if target == actor
        || !state.players[target.index()].alive
        || (state.players[actor.index()].rende_given_targets_mask & (1u8 << target.0)) != 0
    {
        return Err(ActionError::InvalidTargetSelection(format!(
            "{target:?} is not a valid Rende target (must be alive, other, and not yet given cards this Play phase)"
        )));
    }
    Ok(())
}

fn rende_apply_active<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    sink: &mut S,
) -> bool {
    let Some(&target) = targets.first() else {
        return false;
    };
    if cards.is_empty() {
        return false;
    }
    let given = cards.len().min(u8::MAX as usize) as u8;
    let p = &mut state.players[actor.index()];
    p.rende_given_targets_mask |= 1u8 << target.0;
    p.rende_given_count = p.rende_given_count.saturating_add(given);
    let should_offer_virtual = p.rende_given_count >= 2 && !p.rende_virtual_used;
    sink.emit(GameEvent::SkillTriggered {
        seat: actor,
        skill_id: SkillId::Rende,
        timing: Timing::PhasePlayStart,
    });
    if should_offer_virtual {
        push_skill_action(
            state,
            SkillActionFrame::new(
                actor,
                SkillActionState::ShuCombat(ShuCombatSkillState::RendeChooseBasic),
            ),
        );
    }
    // Push card moves in chunks of at most MOVE_BATCH_MAX_CARDS (reverse chunk order for LIFO).
    for chunk in cards.chunks(MOVE_BATCH_MAX_CARDS).rev() {
        let mut batch: FixedVec<(CardId, Zone, Option<CardKind>), MOVE_BATCH_MAX_CARDS> =
            FixedVec::new();
        for &c in chunk {
            batch.push((c, Zone::Hand(target), None));
        }
        push_move_cards(state, batch.as_slice(), MoveReason::Obtain, Some(actor));
    }
    true
}

fn rende_enumerate_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if !seat_has_active_skill(state, seat, SkillId::Rende) {
        return;
    }
    let hand = state.zones.hand(seat);
    if hand.is_empty() {
        return;
    }
    let mask = state.players[seat.index()].rende_given_targets_mask;
    let mut added = 0usize;
    for &t in alive_seats_in_order(state, seat).iter() {
        if t == seat || (mask & (1u8 << t.0)) != 0 {
            continue;
        }
        // Deterministic bounded representative subsets: 1-card, 2-card, and all-hand.
        out.push(Action::UseActiveSkill {
            skill_id: SkillId::Rende,
            cards: vec![hand[0]],
            targets: vec![t],
            option: None,
        });
        added += 1;
        if added >= 16 {
            break;
        }
        if hand.len() >= 2 {
            out.push(Action::UseActiveSkill {
                skill_id: SkillId::Rende,
                cards: vec![hand[0], hand[1]],
                targets: vec![t],
                option: None,
            });
            added += 1;
            if added >= 16 {
                break;
            }
        }
        if hand.len() >= 3 {
            out.push(Action::UseActiveSkill {
                skill_id: SkillId::Rende,
                cards: hand.to_vec(),
                targets: vec![t],
                option: None,
            });
            added += 1;
            if added >= 16 {
                break;
            }
        }
    }
}

fn rende_step_choose_basic(state: &mut GameState, owner: Seat) -> bool {
    let p = &state.players[owner.index()];
    if !p.alive || p.rende_virtual_used || !rende_has_any_legal_basic(state, owner) {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn rende_step_select_slash_target(
    state: &mut GameState,
    owner: Seat,
    slash_kind: CardKind,
) -> bool {
    let p = &state.players[owner.index()];
    if !p.alive
        || p.rende_virtual_used
        || !can_use_slash_in_play_phase(state, owner)
        || rende_slash_eligible_targets(state, owner, slash_kind).is_empty()
    {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn rende_prompt_choose_basic(state: &GameState, owner: Seat) -> PromptKind {
    let mut options = Vec::with_capacity(6);
    for opt in RendeBasicOption::ALL_PLAYABLE {
        if rende_option_is_legal(state, owner, opt) {
            options.push(PromptOption {
                index: opt.option_index(),
                key: opt.key().to_owned(),
            });
        }
    }
    options.push(PromptOption {
        index: RendeBasicOption::Pass.option_index(),
        key: RendeBasicOption::Pass.key().to_owned(),
    });
    PromptKind::ChooseOption {
        reason: ChooseOptionReason::RendeVirtualBasic,
        options,
    }
}

fn rende_prompt_select_slash_target(
    state: &GameState,
    owner: Seat,
    slash_kind: CardKind,
) -> PromptKind {
    let play = CardPlay::from_virtual(slash_kind, &[], Some(SkillId::Rende));
    let eligible = rende_slash_eligible_targets(state, owner, slash_kind);
    let max_count = (equip::slash_max_targets(state, owner, &play) as u8).min(eligible.len() as u8);
    PromptKind::SelectTargets {
        min_count: 1,
        max_count,
        allow_pass: true,
        eligible_targets: eligible.as_slice().to_vec(),
        reason: SelectTargetsReason::SkillTarget,
    }
}

fn rende_validate_choose_basic(
    state: &GameState,
    owner: Seat,
    action: &Action,
) -> Result<(), ActionError> {
    match action {
        Action::SelectOption { option_index } => {
            if let Some(opt) = RendeBasicOption::from_option_index(*option_index)
                && rende_option_is_legal(state, owner, opt)
            {
                Ok(())
            } else {
                Err(ActionError::InvalidOptionIndex(*option_index))
            }
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn rende_validate_select_slash_target(
    state: &GameState,
    owner: Seat,
    slash_kind: CardKind,
    action: &Action,
) -> Result<(), ActionError> {
    let play = CardPlay::from_virtual(slash_kind, &[], Some(SkillId::Rende));
    match action {
        Action::Pass => Ok(()),
        Action::ConfirmTargets { targets } => validate_slash_targets(state, owner, &play, targets),
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn rende_apply_choose_basic<S: EventSink>(
    state: &mut GameState,
    owner: Seat,
    action: Action,
    sink: &mut S,
) {
    if let Action::SelectOption { option_index } = action
        && let Some(opt) = RendeBasicOption::from_option_index(option_index)
    {
        match opt {
            RendeBasicOption::Slash => {
                push_skill_action(
                    state,
                    SkillActionFrame::new(
                        owner,
                        SkillActionState::ShuCombat(ShuCombatSkillState::RendeSelectSlashTarget {
                            slash_kind: CardKind::Slash,
                        }),
                    ),
                );
            }
            RendeBasicOption::FireSlash => {
                push_skill_action(
                    state,
                    SkillActionFrame::new(
                        owner,
                        SkillActionState::ShuCombat(ShuCombatSkillState::RendeSelectSlashTarget {
                            slash_kind: CardKind::FireSlash,
                        }),
                    ),
                );
            }
            RendeBasicOption::ThunderSlash => {
                push_skill_action(
                    state,
                    SkillActionFrame::new(
                        owner,
                        SkillActionState::ShuCombat(ShuCombatSkillState::RendeSelectSlashTarget {
                            slash_kind: CardKind::ThunderSlash,
                        }),
                    ),
                );
            }
            RendeBasicOption::Peach => {
                state.players[owner.index()].rende_virtual_used = true;
                let play = CardPlay::from_virtual(CardKind::Peach, &[], Some(SkillId::Rende));
                combat::apply_play_phase_basic_self_card(state, owner, play, sink);
            }
            RendeBasicOption::Alcohol => {
                state.players[owner.index()].rende_virtual_used = true;
                let play = CardPlay::from_virtual(CardKind::Alcohol, &[], Some(SkillId::Rende));
                combat::apply_play_phase_basic_self_card(state, owner, play, sink);
            }
            RendeBasicOption::Pass => {
                // Declined -> keep `rende_virtual_used = false` so a subsequent Rende can still trigger.
            }
        }
    }
}

fn rende_apply_select_slash_target<S: EventSink>(
    state: &mut GameState,
    owner: Seat,
    slash_kind: CardKind,
    action: Action,
    sink: &mut S,
) {
    if let Action::ConfirmTargets { targets } = action
        && !targets.is_empty()
    {
        state.players[owner.index()].rende_virtual_used = true;
        state.players[owner.index()].slash_used_in_play = state.players[owner.index()]
            .slash_used_in_play
            .saturating_add(1);
        let play = CardPlay::from_virtual(slash_kind, &[], Some(SkillId::Rende));
        combat::push_slash(state, owner, play, &targets, false, false, 1, sink);
    }
}

// =============================================================================
// 界关羽: 【义绝】(`Yijue`)
// =============================================================================

fn yijue_validate_active(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Result<(), ActionError> {
    if !seat_has_active_skill(state, actor, SkillId::Yijue)
        || is_phase_once_used(state, actor, SkillId::Yijue)
        || option.is_some()
    {
        return Err(ActionError::InvalidSkillChoice(SkillId::Yijue));
    }
    if cards.len() != 1 {
        return Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: 1,
            actual: cards.len() as u8,
        });
    }
    if !is_hand_or_equip(state, actor, cards[0]) {
        return Err(ActionError::InvalidCardSelection(format!(
            "Yijue requires discarding 1 Hand or EquipmentZone card, got {:?}",
            cards[0]
        )));
    }
    if targets.len() != 1 {
        return Err(ActionError::InvalidTargetSelection(
            "Yijue requires exactly 1 target".into(),
        ));
    }
    let target = targets[0];
    if target == actor
        || !state.players[target.index()].alive
        || state.zones.hand(target).is_empty()
    {
        return Err(ActionError::InvalidTargetSelection(format!(
            "{target:?} is not a valid Yijue target"
        )));
    }
    Ok(())
}

fn yijue_apply_active<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    sink: &mut S,
) -> bool {
    let (Some(&cost_card), Some(&target)) = (cards.first(), targets.first()) else {
        return false;
    };
    mark_phase_once_used(state, actor, SkillId::Yijue);
    sink.emit(GameEvent::SkillTriggered {
        seat: actor,
        skill_id: SkillId::Yijue,
        timing: Timing::PhasePlayStart,
    });
    push_skill_action(
        state,
        SkillActionFrame::new(
            actor,
            SkillActionState::ShuCombat(ShuCombatSkillState::YijueAwaitShow { target }),
        ),
    );
    push_move_cards(
        state,
        &[(cost_card, Zone::DiscardPile, None)],
        MoveReason::Discard,
        Some(actor),
    );
    true
}

fn yijue_enumerate_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if !seat_has_active_skill(state, seat, SkillId::Yijue)
        || is_phase_once_used(state, seat, SkillId::Yijue)
    {
        return;
    }
    let mut costs: Vec<CardId> = state.zones.hand(seat).to_vec();
    for slot in EquipSlot::ALL {
        if let Some(c) = state.zones.equip(seat, slot) {
            costs.push(c);
        }
    }
    let alive = alive_seats_in_order(state, seat);
    let mut added = 0usize;
    'yj: for &c in &costs {
        for &t in alive.iter() {
            if t != seat && !state.zones.hand(t).is_empty() {
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Yijue,
                    cards: vec![c],
                    targets: vec![t],
                    option: None,
                });
                added += 1;
                if added >= 16 {
                    break 'yj;
                }
            }
        }
    }
}

fn yijue_step_await_show(state: &mut GameState, owner: Seat, target: Seat) -> bool {
    if !state.players[owner.index()].alive
        || !state.players[target.index()].alive
        || state.zones.hand(target).is_empty()
    {
        state.stack.pop();
        return false;
    }
    state.open_decision(target);
    true
}

fn yijue_step_check_heal(state: &mut GameState, owner: Seat, target: Seat) -> bool {
    let tp = &state.players[target.index()];
    if !state.players[owner.index()].alive || !tp.alive || tp.hp >= tp.max_hp {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn yijue_prompt_await_show(state: &GameState, target: Seat) -> PromptKind {
    PromptKind::SelectCards {
        min_count: 1,
        max_count: 1,
        allow_pass: false,
        selectable_cards: state.zones.hand(target).to_vec(),
        reason: SelectCardsReason::YijueShow,
        is_combinatorial: false,
    }
}

fn yijue_prompt_check_heal() -> PromptKind {
    PromptKind::ChooseOption {
        reason: ChooseOptionReason::YijueHeal,
        options: vec![
            PromptOption {
                index: 0,
                key: "heal_target".to_owned(),
            },
            PromptOption {
                index: 1,
                key: "decline".to_owned(),
            },
        ],
    }
}

fn yijue_validate_await_show(
    state: &GameState,
    target: Seat,
    action: &Action,
) -> Result<(), ActionError> {
    match action {
        Action::Pass => Err(ActionError::PassNotAllowed),
        Action::ConfirmCards { cards } => {
            if cards.len() != 1 {
                return Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 1,
                    actual: cards.len() as u8,
                });
            }
            if state.zones.zone_of(cards[0]) != Zone::Hand(target) {
                return Err(ActionError::InvalidCardSelection(format!(
                    "Yijue show requires a card in {target:?}'s hand"
                )));
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn yijue_validate_check_heal(action: &Action) -> Result<(), ActionError> {
    match action {
        Action::SelectOption { option_index } if *option_index < 2 => Ok(()),
        Action::SelectOption { option_index } => {
            Err(ActionError::InvalidOptionIndex(*option_index))
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn yijue_apply_await_show<S: EventSink>(
    state: &mut GameState,
    owner: Seat,
    target: Seat,
    action: Action,
    sink: &mut S,
) {
    if let Action::ConfirmCards { cards } = action
        && let Some(&shown) = cards.first()
    {
        let def = card_def(shown);
        sink.emit(GameEvent::CardShown {
            seat: target,
            card_id: shown,
            suit: def.suit,
            rank: def.rank,
        });
        match def.suit.color() {
            CardColor::Black => {
                let tp = &mut state.players[target.index()];
                tp.skills_sealed_until_turn_end = true;
                tp.hand_cards_banned_until_turn_end = true;
                tp.yijue_heart_slash_from_mask |= 1u8 << owner.0;
            }
            CardColor::Red => {
                push_skill_action(
                    state,
                    SkillActionFrame::new(
                        owner,
                        SkillActionState::ShuCombat(ShuCombatSkillState::YijueCheckHeal { target }),
                    ),
                );
                push_move_cards(
                    state,
                    &[(shown, Zone::Hand(owner), None)],
                    MoveReason::Obtain,
                    Some(owner),
                );
            }
            CardColor::Colorless => {}
        }
    }
}

fn yijue_apply_check_heal<S: EventSink>(
    state: &mut GameState,
    target: Seat,
    action: Action,
    sink: &mut S,
) {
    if let Action::SelectOption { option_index: 0 } = action {
        let tp = &mut state.players[target.index()];
        if tp.alive && tp.hp < tp.max_hp {
            tp.hp += 1;
            sink.emit(GameEvent::HpRecovered {
                seat: target,
                amount: 1,
            });
        }
    }
}

// =============================================================================
// 界赵云: 【涯角】(`Yajiao`)
// =============================================================================

#[inline]
const fn yajiao_category_group(kind: CardKind) -> u8 {
    match kind.category() {
        CardCategory::Basic => 0,
        CardCategory::Trick | CardCategory::DelayedTrick => 1,
        CardCategory::Equipment => 2,
    }
}

fn yajiao_subject_card_kind(
    state: &GameState,
    seat: Seat,
    subject_frame_idx: Option<u8>,
) -> Option<CardKind> {
    if seat == state.active_turn_seat {
        return None;
    }
    match subject_frame(state, subject_frame_idx)? {
        Frame::BasicEffect(f) if f.actor == seat && f.from_hand => Some(f.card_play.kind),
        Frame::Nullify(f) if f.last_user == Some(seat) && f.last_from_hand => {
            Some(CardKind::Nullification)
        }
        Frame::Slash(f) if f.user == seat && !f.card_play.cards.is_empty() => {
            Some(f.card_play.kind)
        }
        _ => None,
    }
}

fn yajiao_eligible_targets(state: &GameState, owner: Seat) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    for &t in alive_seats_in_order(state, owner).iter() {
        if in_attack_range(state, owner, t) {
            out.push(t);
        }
    }
    out
}

fn return_yajiao_card_to_draw_top(state: &mut GameState, card_id: CardId, actor: Option<Seat>) {
    if state.zones.zone_of(card_id) == Zone::ProcessingZone {
        push_move_cards_to_draw_top(
            state,
            &[(card_id, Zone::DrawPile, None)],
            MoveReason::Rule,
            actor,
        );
    }
}

fn yajiao_execute_trigger<S: EventSink>(
    state: &mut GameState,
    seat: Seat,
    subject_frame_idx: Option<u8>,
    sink: &mut S,
) {
    let Some(played_kind) = yajiao_subject_card_kind(state, seat, subject_frame_idx) else {
        return;
    };
    if state.zones.draw_pile().is_empty() && !state.zones.discard_pile().is_empty() {
        reshuffle_discard_into_draw_pile(state, sink);
    }
    let Some(&top_card) = state.zones.draw_pile().first() else {
        return;
    };
    let def = card_def(top_card);
    sink.emit(GameEvent::CardShown {
        seat,
        card_id: top_card,
        suit: def.suit,
        rank: def.rank,
    });
    let same_category = yajiao_category_group(played_kind) == yajiao_category_group(def.kind);
    let yajiao_state = if same_category {
        ShuCombatSkillState::YajiaoSameGive { card: top_card }
    } else {
        ShuCombatSkillState::YajiaoDiffChoice { card: top_card }
    };
    push_skill_action(
        state,
        SkillActionFrame::new(seat, SkillActionState::ShuCombat(yajiao_state)),
    );
    push_move_cards(
        state,
        &[(top_card, Zone::ProcessingZone, None)],
        MoveReason::Rule,
        Some(seat),
    );
}

fn yajiao_step_same_give(state: &mut GameState, owner: Seat, card_id: CardId) -> bool {
    if state.zones.zone_of(card_id) != Zone::ProcessingZone {
        state.stack.pop();
        return false;
    }
    if !state.players[owner.index()].alive || yajiao_eligible_targets(state, owner).is_empty() {
        state.stack.pop();
        return_yajiao_card_to_draw_top(state, card_id, Some(owner));
        return false;
    }
    state.open_decision(owner);
    true
}

fn yajiao_step_diff_choice(state: &mut GameState, owner: Seat, card_id: CardId) -> bool {
    if state.zones.zone_of(card_id) != Zone::ProcessingZone {
        state.stack.pop();
        return false;
    }
    if !state.players[owner.index()].alive {
        state.stack.pop();
        return_yajiao_card_to_draw_top(state, card_id, Some(owner));
        return false;
    }
    state.open_decision(owner);
    true
}

fn yajiao_prompt_same_give(state: &GameState, owner: Seat) -> PromptKind {
    PromptKind::SelectTargets {
        min_count: 1,
        max_count: 1,
        allow_pass: true,
        eligible_targets: yajiao_eligible_targets(state, owner).as_slice().to_vec(),
        reason: SelectTargetsReason::YajiaoGive,
    }
}

fn yajiao_prompt_diff_choice() -> PromptKind {
    PromptKind::ChooseOption {
        reason: ChooseOptionReason::YajiaoDiscard,
        options: vec![
            PromptOption {
                index: 0,
                key: "discard".to_owned(),
            },
            PromptOption {
                index: 1,
                key: "keep_on_top".to_owned(),
            },
        ],
    }
}

fn yajiao_validate_same_give(
    state: &GameState,
    owner: Seat,
    action: &Action,
) -> Result<(), ActionError> {
    match action {
        Action::Pass => Ok(()),
        Action::ConfirmTargets { targets } => {
            if targets.len() != 1 {
                return Err(ActionError::InvalidTargetSelection(
                    "Yajiao requires exactly 1 target in attack range".into(),
                ));
            }
            let t = targets[0];
            if !in_attack_range(state, owner, t) {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{t:?} is not in {owner:?}'s attack range for Yajiao"
                )));
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn yajiao_validate_diff_choice(action: &Action) -> Result<(), ActionError> {
    match action {
        Action::SelectOption { option_index } if *option_index < 2 => Ok(()),
        Action::SelectOption { option_index } => {
            Err(ActionError::InvalidOptionIndex(*option_index))
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn yajiao_apply_same_give(state: &mut GameState, owner: Seat, card_id: CardId, action: Action) {
    match action {
        Action::ConfirmTargets { targets } => {
            if let Some(&target) = targets.first()
                && state.zones.zone_of(card_id) == Zone::ProcessingZone
            {
                push_move_cards(
                    state,
                    &[(card_id, Zone::Hand(target), None)],
                    MoveReason::Obtain,
                    Some(owner),
                );
            }
        }
        _ => {
            return_yajiao_card_to_draw_top(state, card_id, Some(owner));
        }
    }
}

fn yajiao_apply_diff_choice(state: &mut GameState, owner: Seat, card_id: CardId, action: Action) {
    match action {
        Action::SelectOption { option_index: 0 } => {
            if state.zones.zone_of(card_id) == Zone::ProcessingZone {
                push_move_cards(
                    state,
                    &[(card_id, Zone::DiscardPile, None)],
                    MoveReason::Discard,
                    Some(owner),
                );
            }
        }
        _ => {
            return_yajiao_card_to_draw_top(state, card_id, Some(owner));
        }
    }
}

// =============================================================================
// 界马超: 【铁骑】(`Tieqi`)
// =============================================================================

#[inline]
fn is_tieqi_matching_card(state: &GameState, seat: Seat, suit: Suit, card_id: CardId) -> bool {
    let in_zone = match state.zones.zone_of(card_id) {
        Zone::Hand(s) => s == seat,
        Zone::EquipmentZone(s, _) => s == seat,
        _ => false,
    };
    in_zone && card_def(card_id).suit == suit
}

fn has_tieqi_matching_card(state: &GameState, seat: Seat, suit: Suit) -> bool {
    if state
        .zones
        .hand(seat)
        .iter()
        .any(|&c| card_def(c).suit == suit)
    {
        return true;
    }
    EquipSlot::ALL.iter().any(|&slot| {
        state
            .zones
            .equip(seat, slot)
            .is_some_and(|c| card_def(c).suit == suit)
    })
}

fn tieqi_matching_cards(state: &GameState, seat: Seat, suit: Suit) -> Vec<CardId> {
    let mut out: Vec<CardId> = state
        .zones
        .hand(seat)
        .iter()
        .copied()
        .filter(|&c| card_def(c).suit == suit)
        .collect();
    for slot in EquipSlot::ALL {
        if let Some(c) = state.zones.equip(seat, slot)
            && card_def(c).suit == suit
        {
            out.push(c);
        }
    }
    out
}

fn tieqi_execute_trigger(state: &mut GameState, seat: Seat, subject_frame_idx: Option<u8>) {
    let Some(target) = subject_slash_frame(state, subject_frame_idx)
        .and_then(|slash| slash.targets.get(usize::from(slash.target_idx)).copied())
    else {
        return;
    };
    if !state.players[target.index()].alive {
        return;
    }
    // Seal non-locked General skills immediately BEFORE Judge (does not seal Locked skills).
    state.players[target.index()].skills_sealed_until_turn_end = true;
    push_skill_action(
        state,
        SkillActionFrame::new(
            seat,
            SkillActionState::ShuCombat(ShuCombatSkillState::TieqiAwaitJudge {
                target,
                slash_frame_idx: subject_frame_idx,
            }),
        ),
    );
    push_judge(state, seat);
}

fn tieqi_step_await_discard(
    state: &mut GameState,
    target: Seat,
    suit: Suit,
    slash_frame_idx: Option<u8>,
) -> bool {
    if !state.players[target.index()].alive {
        state.stack.pop();
        return false;
    }
    if !has_tieqi_matching_card(state, target, suit) {
        if let Some(slash) = subject_slash_frame_mut(state, slash_frame_idx) {
            slash.cannot_jink = true;
        }
        state.stack.pop();
        return false;
    }
    state.open_decision(target);
    true
}

fn tieqi_prompt(state: &GameState, target: Seat, suit: Suit) -> PromptKind {
    PromptKind::SelectCards {
        min_count: 1,
        max_count: 1,
        allow_pass: true,
        selectable_cards: tieqi_matching_cards(state, target, suit),
        reason: SelectCardsReason::TieqiDiscard,
        is_combinatorial: false,
    }
}

fn tieqi_validate(
    state: &GameState,
    target: Seat,
    suit: Suit,
    action: &Action,
) -> Result<(), ActionError> {
    match action {
        Action::Pass => Ok(()),
        Action::ConfirmCards { cards } => {
            if cards.len() != 1 {
                return Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 1,
                    actual: cards.len() as u8,
                });
            }
            if !is_tieqi_matching_card(state, target, suit, cards[0]) {
                return Err(ActionError::InvalidCardSelection(format!(
                    "Tieqi discard requires a {:?} card in {target:?}'s hand or equip",
                    suit
                )));
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn tieqi_apply(state: &mut GameState, target: Seat, slash_frame_idx: Option<u8>, action: Action) {
    match action {
        Action::ConfirmCards { cards } => {
            if let Some(&card_id) = cards.first() {
                push_move_cards(
                    state,
                    &[(card_id, Zone::DiscardPile, None)],
                    MoveReason::Discard,
                    Some(target),
                );
            }
        }
        _ => {
            if let Some(slash) = subject_slash_frame_mut(state, slash_frame_idx) {
                slash.cannot_jink = true;
            }
        }
    }
}
