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
    Frame, GameState, MOVE_BATCH_MAX_CARDS, RequestCardFrame, RequestCardKind, SkillActionFrame,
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

pub(crate) fn step_skill_action<S: EventSink>(state: &mut GameState, _sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::SkillAction(frame) = top.frame else {
        return false;
    };
    match frame.skill_id {
        SkillId::Tieqi => tieqi_step(state, frame),
        SkillId::Yijue => yijue_step(state, frame),
        SkillId::Yajiao => yajiao_step(state, frame),
        SkillId::Rende => rende_step(state, frame),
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
        SkillId::Tieqi => tieqi_prompt(state, frame),
        SkillId::Yijue => yijue_prompt(state, frame),
        SkillId::Yajiao => yajiao_prompt(state, frame),
        SkillId::Rende => rende_prompt(state, frame),
        _ => None,
    }
}

pub(crate) fn skill_action_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    match frame.skill_id {
        SkillId::Tieqi => tieqi_prompt_label(frame),
        SkillId::Yijue => yijue_prompt_label(frame),
        SkillId::Yajiao => yajiao_prompt_label(frame),
        SkillId::Rende => rende_prompt_label(frame),
        _ => None,
    }
}

pub(crate) fn validate_skill_action(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match frame.skill_id {
        SkillId::Tieqi => tieqi_validate(state, frame, action),
        SkillId::Yijue => yijue_validate(state, frame, action),
        SkillId::Yajiao => yajiao_validate(state, frame, action),
        SkillId::Rende => rende_validate(state, frame, action),
        _ => Err(ActionError::NoActivePrompt),
    }
}

pub(crate) fn apply_skill_action<S: EventSink>(
    state: &mut GameState,
    _actor: Seat,
    action: Action,
    sink: &mut S,
) {
    let Some(entry) = state.stack.pop() else {
        return;
    };
    let Frame::SkillAction(frame) = entry.frame else {
        return;
    };
    match frame.skill_id {
        SkillId::Tieqi => tieqi_apply(state, frame, action),
        SkillId::Yijue => yijue_apply(state, frame, action, sink),
        SkillId::Yajiao => yajiao_apply(state, frame, action),
        SkillId::Rende => rende_apply(state, frame, action, sink),
        _ => {}
    }
}

pub(crate) fn on_skill_action_return<S: EventSink>(
    state: &mut GameState,
    parent_idx: usize,
    ret: FrameReturn,
    _sink: &mut S,
) {
    let Some(Frame::SkillAction(frame)) = state
        .stack
        .as_mut_slice()
        .get_mut(parent_idx)
        .map(|e| &mut e.frame)
    else {
        return;
    };
    if frame.skill_id == SkillId::Tieqi {
        tieqi_on_return(frame, ret);
    }
}

pub(crate) fn cleanup_skill_action<S: EventSink>(
    state: &mut GameState,
    frame: SkillActionFrame,
    sink: &mut S,
) {
    if frame.skill_id == SkillId::Yajiao
        && let Some(card_id) = frame.card
    {
        combat::cleanup_processing_cards_raw(state, &[card_id], sink);
    }
}

// =============================================================================
// 界刘备: 【仁德】(`Rende`)
// =============================================================================

const RENDE_CHOOSE_BASIC: u8 = 0;
const RENDE_SELECT_SLASH_TARGET: u8 = 1;

const RENDE_OPT_SLASH: u8 = 0;
const RENDE_OPT_FIRE_SLASH: u8 = 1;
const RENDE_OPT_THUNDER_SLASH: u8 = 2;
const RENDE_OPT_PEACH: u8 = 3;
const RENDE_OPT_ALCOHOL: u8 = 4;
const RENDE_OPT_PASS: u8 = 5;

#[inline]
const fn rende_option_to_slash_kind(option: u8) -> Option<CardKind> {
    match option {
        RENDE_OPT_SLASH => Some(CardKind::Slash),
        RENDE_OPT_FIRE_SLASH => Some(CardKind::FireSlash),
        RENDE_OPT_THUNDER_SLASH => Some(CardKind::ThunderSlash),
        _ => None,
    }
}

fn rende_legal_basic_mask(state: &GameState, seat: Seat) -> u8 {
    let p = &state.players[seat.index()];
    if !p.alive {
        return 0;
    }
    let mut mask = 0u8;
    if can_use_slash_in_play_phase(state, seat) {
        let alive = alive_seats_in_order(state, seat);
        for (opt, kind) in [
            (RENDE_OPT_SLASH, CardKind::Slash),
            (RENDE_OPT_FIRE_SLASH, CardKind::FireSlash),
            (RENDE_OPT_THUNDER_SLASH, CardKind::ThunderSlash),
        ] {
            let play = CardPlay::from_virtual(kind, &[], Some(SkillId::Rende));
            if alive
                .iter()
                .any(|&t| is_valid_card_target(state, seat, &play, t))
            {
                mask |= 1u8 << opt;
            }
        }
    }
    if p.hp < p.max_hp {
        mask |= 1u8 << RENDE_OPT_PEACH;
    }
    if p.alcohol_used_in_play < 1 && !p.drunk {
        mask |= 1u8 << RENDE_OPT_ALCOHOL;
    }
    mask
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
            SkillActionFrame {
                skill_id: SkillId::Rende,
                owner: actor,
                stage: RENDE_CHOOSE_BASIC,
                ..SkillActionFrame::default()
            },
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

fn rende_step(state: &mut GameState, frame: SkillActionFrame) -> bool {
    match frame.stage {
        RENDE_CHOOSE_BASIC => {
            let p = &state.players[frame.owner.index()];
            if !p.alive || p.rende_virtual_used || rende_legal_basic_mask(state, frame.owner) == 0 {
                state.stack.pop();
                return false;
            }
            state.open_decision(frame.owner);
            true
        }
        RENDE_SELECT_SLASH_TARGET => {
            let p = &state.players[frame.owner.index()];
            let Some(kind) = rende_option_to_slash_kind(frame.aux[0]) else {
                state.stack.pop();
                return false;
            };
            if !p.alive
                || p.rende_virtual_used
                || !can_use_slash_in_play_phase(state, frame.owner)
                || rende_slash_eligible_targets(state, frame.owner, kind).is_empty()
            {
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

fn rende_prompt(state: &GameState, frame: &SkillActionFrame) -> Option<PromptKind> {
    match frame.stage {
        RENDE_CHOOSE_BASIC => {
            let mask = rende_legal_basic_mask(state, frame.owner);
            let mut options = Vec::with_capacity(6);
            for (idx, key) in [
                (RENDE_OPT_SLASH, "slash"),
                (RENDE_OPT_FIRE_SLASH, "fire_slash"),
                (RENDE_OPT_THUNDER_SLASH, "thunder_slash"),
                (RENDE_OPT_PEACH, "peach"),
                (RENDE_OPT_ALCOHOL, "alcohol"),
            ] {
                if (mask & (1u8 << idx)) != 0 {
                    options.push(PromptOption {
                        index: idx,
                        key: key.to_owned(),
                    });
                }
            }
            options.push(PromptOption {
                index: RENDE_OPT_PASS,
                key: "pass".to_owned(),
            });
            Some(PromptKind::ChooseOption {
                reason: ChooseOptionReason::RendeVirtualBasic,
                options,
            })
        }
        RENDE_SELECT_SLASH_TARGET => {
            let kind = rende_option_to_slash_kind(frame.aux[0])?;
            let play = CardPlay::from_virtual(kind, &[], Some(SkillId::Rende));
            let eligible = rende_slash_eligible_targets(state, frame.owner, kind);
            let max_count = (equip::slash_max_targets(state, frame.owner, &play) as u8)
                .min(eligible.len() as u8);
            Some(PromptKind::SelectTargets {
                min_count: 1,
                max_count,
                allow_pass: true,
                eligible_targets: eligible.as_slice().to_vec(),
                reason: SelectTargetsReason::SkillTarget,
            })
        }
        _ => None,
    }
}

fn rende_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    match frame.stage {
        RENDE_CHOOSE_BASIC => Some("ChooseOption"),
        RENDE_SELECT_SLASH_TARGET => Some("SelectTargets"),
        _ => None,
    }
}

fn rende_validate(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match frame.stage {
        RENDE_CHOOSE_BASIC => match action {
            Action::SelectOption { option_index } => {
                let mask = rende_legal_basic_mask(state, frame.owner);
                if *option_index == RENDE_OPT_PASS
                    || (*option_index < RENDE_OPT_PASS && (mask & (1u8 << *option_index)) != 0)
                {
                    Ok(())
                } else {
                    Err(ActionError::InvalidOptionIndex(*option_index))
                }
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        RENDE_SELECT_SLASH_TARGET => {
            let Some(kind) = rende_option_to_slash_kind(frame.aux[0]) else {
                return Err(ActionError::NoActivePrompt);
            };
            let play = CardPlay::from_virtual(kind, &[], Some(SkillId::Rende));
            match action {
                Action::Pass => Ok(()),
                Action::ConfirmTargets { targets } => {
                    validate_slash_targets(state, frame.owner, &play, targets)
                }
                _ => Err(ActionError::WrongActionForPrompt),
            }
        }
        _ => Err(ActionError::NoActivePrompt),
    }
}

fn rende_apply<S: EventSink>(
    state: &mut GameState,
    mut frame: SkillActionFrame,
    action: Action,
    sink: &mut S,
) {
    match frame.stage {
        RENDE_CHOOSE_BASIC => {
            if let Action::SelectOption { option_index } = action {
                match option_index {
                    RENDE_OPT_SLASH | RENDE_OPT_FIRE_SLASH | RENDE_OPT_THUNDER_SLASH => {
                        frame.stage = RENDE_SELECT_SLASH_TARGET;
                        frame.aux[0] = option_index;
                        push_skill_action(state, frame);
                    }
                    RENDE_OPT_PEACH => {
                        state.players[frame.owner.index()].rende_virtual_used = true;
                        let play =
                            CardPlay::from_virtual(CardKind::Peach, &[], Some(SkillId::Rende));
                        combat::apply_play_phase_basic_self_card(state, frame.owner, play, sink);
                    }
                    RENDE_OPT_ALCOHOL => {
                        state.players[frame.owner.index()].rende_virtual_used = true;
                        let play =
                            CardPlay::from_virtual(CardKind::Alcohol, &[], Some(SkillId::Rende));
                        combat::apply_play_phase_basic_self_card(state, frame.owner, play, sink);
                    }
                    _ => {
                        // Declined -> keep `rende_virtual_used = false` so a subsequent Rende can still trigger.
                    }
                }
            }
        }
        RENDE_SELECT_SLASH_TARGET => {
            if let (Some(kind), Action::ConfirmTargets { targets }) =
                (rende_option_to_slash_kind(frame.aux[0]), action)
                && !targets.is_empty()
            {
                state.players[frame.owner.index()].rende_virtual_used = true;
                state.players[frame.owner.index()].slash_used_in_play = state.players
                    [frame.owner.index()]
                .slash_used_in_play
                .saturating_add(1);
                let play = CardPlay::from_virtual(kind, &[], Some(SkillId::Rende));
                combat::push_slash(state, frame.owner, play, &targets, false, false, 1, sink);
            }
        }
        _ => {}
    }
}

// =============================================================================
// 界关羽: 【义绝】(`Yijue`)
// =============================================================================

const YIJUE_AWAIT_SHOW: u8 = 0;
const YIJUE_CHECK_HEAL: u8 = 1;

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
        SkillActionFrame {
            skill_id: SkillId::Yijue,
            owner: actor,
            stage: YIJUE_AWAIT_SHOW,
            target: Some(target),
            ..SkillActionFrame::default()
        },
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

fn yijue_step(state: &mut GameState, frame: SkillActionFrame) -> bool {
    match frame.stage {
        YIJUE_AWAIT_SHOW => {
            let Some(target) = frame.target else {
                state.stack.pop();
                return false;
            };
            if !state.players[frame.owner.index()].alive
                || !state.players[target.index()].alive
                || state.zones.hand(target).is_empty()
            {
                state.stack.pop();
                return false;
            }
            state.open_decision(target);
            true
        }
        YIJUE_CHECK_HEAL => {
            let Some(target) = frame.target else {
                state.stack.pop();
                return false;
            };
            let tp = &state.players[target.index()];
            if !state.players[frame.owner.index()].alive || !tp.alive || tp.hp >= tp.max_hp {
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

fn yijue_prompt(state: &GameState, frame: &SkillActionFrame) -> Option<PromptKind> {
    match frame.stage {
        YIJUE_AWAIT_SHOW => {
            let target = frame.target?;
            Some(PromptKind::SelectCards {
                min_count: 1,
                max_count: 1,
                allow_pass: false,
                selectable_cards: state.zones.hand(target).to_vec(),
                reason: SelectCardsReason::YijueShow,
                is_combinatorial: false,
            })
        }
        YIJUE_CHECK_HEAL => Some(PromptKind::ChooseOption {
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
        }),
        _ => None,
    }
}

fn yijue_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    match frame.stage {
        YIJUE_AWAIT_SHOW => Some("SelectCards"),
        YIJUE_CHECK_HEAL => Some("ChooseOption"),
        _ => None,
    }
}

fn yijue_validate(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match frame.stage {
        YIJUE_AWAIT_SHOW => {
            let Some(target) = frame.target else {
                return Err(ActionError::NoActivePrompt);
            };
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
        YIJUE_CHECK_HEAL => match action {
            Action::SelectOption { option_index } if *option_index < 2 => Ok(()),
            Action::SelectOption { option_index } => {
                Err(ActionError::InvalidOptionIndex(*option_index))
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        _ => Err(ActionError::NoActivePrompt),
    }
}

fn yijue_apply<S: EventSink>(
    state: &mut GameState,
    mut frame: SkillActionFrame,
    action: Action,
    sink: &mut S,
) {
    match frame.stage {
        YIJUE_AWAIT_SHOW => {
            if let (Some(target), Action::ConfirmCards { cards }) = (frame.target, action)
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
                        tp.yijue_heart_slash_from_mask |= 1u8 << frame.owner.0;
                    }
                    CardColor::Red => {
                        frame.stage = YIJUE_CHECK_HEAL;
                        frame.card = Some(shown);
                        push_skill_action(state, frame);
                        push_move_cards(
                            state,
                            &[(shown, Zone::Hand(frame.owner), None)],
                            MoveReason::Obtain,
                            Some(frame.owner),
                        );
                    }
                    CardColor::Colorless => {}
                }
            }
        }
        YIJUE_CHECK_HEAL => {
            if let (Some(target), Action::SelectOption { option_index: 0 }) = (frame.target, action)
            {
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
        _ => {}
    }
}

// =============================================================================
// 界赵云: 【涯角】(`Yajiao`)
// =============================================================================

const YAJIAO_SAME_GIVE: u8 = 0;
const YAJIAO_DIFF_CHOICE: u8 = 1;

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
    push_skill_action(
        state,
        SkillActionFrame {
            skill_id: SkillId::Yajiao,
            owner: seat,
            stage: if same_category {
                YAJIAO_SAME_GIVE
            } else {
                YAJIAO_DIFF_CHOICE
            },
            card: Some(top_card),
            ..SkillActionFrame::default()
        },
    );
    push_move_cards(
        state,
        &[(top_card, Zone::ProcessingZone, None)],
        MoveReason::Rule,
        Some(seat),
    );
}

fn yajiao_step(state: &mut GameState, frame: SkillActionFrame) -> bool {
    let Some(card_id) = frame.card else {
        state.stack.pop();
        return false;
    };
    if state.zones.zone_of(card_id) != Zone::ProcessingZone {
        state.stack.pop();
        return false;
    }
    if !state.players[frame.owner.index()].alive {
        state.stack.pop();
        return_yajiao_card_to_draw_top(state, card_id, Some(frame.owner));
        return false;
    }
    match frame.stage {
        YAJIAO_SAME_GIVE => {
            if yajiao_eligible_targets(state, frame.owner).is_empty() {
                state.stack.pop();
                return_yajiao_card_to_draw_top(state, card_id, Some(frame.owner));
                return false;
            }
            state.open_decision(frame.owner);
            true
        }
        YAJIAO_DIFF_CHOICE => {
            state.open_decision(frame.owner);
            true
        }
        _ => {
            state.stack.pop();
            return_yajiao_card_to_draw_top(state, card_id, Some(frame.owner));
            false
        }
    }
}

fn yajiao_prompt(state: &GameState, frame: &SkillActionFrame) -> Option<PromptKind> {
    match frame.stage {
        YAJIAO_SAME_GIVE => Some(PromptKind::SelectTargets {
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            eligible_targets: yajiao_eligible_targets(state, frame.owner)
                .as_slice()
                .to_vec(),
            reason: SelectTargetsReason::YajiaoGive,
        }),
        YAJIAO_DIFF_CHOICE => Some(PromptKind::ChooseOption {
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
        }),
        _ => None,
    }
}

fn yajiao_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    match frame.stage {
        YAJIAO_SAME_GIVE => Some("SelectTargets"),
        YAJIAO_DIFF_CHOICE => Some("ChooseOption"),
        _ => None,
    }
}

fn yajiao_validate(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match frame.stage {
        YAJIAO_SAME_GIVE => match action {
            Action::Pass => Ok(()),
            Action::ConfirmTargets { targets } => {
                if targets.len() != 1 {
                    return Err(ActionError::InvalidTargetSelection(
                        "Yajiao requires exactly 1 target in attack range".into(),
                    ));
                }
                let t = targets[0];
                if !in_attack_range(state, frame.owner, t) {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "{t:?} is not in {:?}'s attack range for Yajiao",
                        frame.owner
                    )));
                }
                Ok(())
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        YAJIAO_DIFF_CHOICE => match action {
            Action::SelectOption { option_index } if *option_index < 2 => Ok(()),
            Action::SelectOption { option_index } => {
                Err(ActionError::InvalidOptionIndex(*option_index))
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        _ => Err(ActionError::NoActivePrompt),
    }
}

fn yajiao_apply(state: &mut GameState, frame: SkillActionFrame, action: Action) {
    let Some(card_id) = frame.card else {
        return;
    };
    match frame.stage {
        YAJIAO_SAME_GIVE => match action {
            Action::ConfirmTargets { targets } => {
                if let Some(&target) = targets.first()
                    && state.zones.zone_of(card_id) == Zone::ProcessingZone
                {
                    push_move_cards(
                        state,
                        &[(card_id, Zone::Hand(target), None)],
                        MoveReason::Obtain,
                        Some(frame.owner),
                    );
                }
            }
            _ => {
                return_yajiao_card_to_draw_top(state, card_id, Some(frame.owner));
            }
        },
        YAJIAO_DIFF_CHOICE => match action {
            Action::SelectOption { option_index: 0 } => {
                if state.zones.zone_of(card_id) == Zone::ProcessingZone {
                    push_move_cards(
                        state,
                        &[(card_id, Zone::DiscardPile, None)],
                        MoveReason::Discard,
                        Some(frame.owner),
                    );
                }
            }
            _ => {
                return_yajiao_card_to_draw_top(state, card_id, Some(frame.owner));
            }
        },
        _ => {}
    }
}

// =============================================================================
// 界马超: 【铁骑】(`Tieqi`)
// =============================================================================

const TIEQI_AWAIT_JUDGE: u8 = 0;
const TIEQI_AWAIT_DISCARD: u8 = 1;
const TIEQI_DONE: u8 = 2;

#[inline]
const fn suit_to_u8(suit: Suit) -> u8 {
    match suit {
        Suit::Spade => 0,
        Suit::Heart => 1,
        Suit::Club => 2,
        Suit::Diamond => 3,
    }
}

#[inline]
const fn u8_to_suit(v: u8) -> Suit {
    match v {
        0 => Suit::Spade,
        1 => Suit::Heart,
        2 => Suit::Club,
        _ => Suit::Diamond,
    }
}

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
        SkillActionFrame {
            skill_id: SkillId::Tieqi,
            owner: seat,
            stage: TIEQI_AWAIT_JUDGE,
            target: Some(target),
            subject_frame_idx,
            ..SkillActionFrame::default()
        },
    );
    push_judge(state, seat);
}

fn tieqi_step(state: &mut GameState, frame: SkillActionFrame) -> bool {
    match frame.stage {
        TIEQI_AWAIT_DISCARD => {
            let Some(target) = frame.target else {
                state.stack.pop();
                return false;
            };
            if !state.players[target.index()].alive {
                state.stack.pop();
                return false;
            }
            let suit = u8_to_suit(frame.aux[0]);
            if !has_tieqi_matching_card(state, target, suit) {
                if let Some(slash) = subject_slash_frame_mut(state, frame.subject_frame_idx) {
                    slash.cannot_jink = true;
                }
                state.stack.pop();
                return false;
            }
            state.open_decision(target);
            true
        }
        _ => {
            state.stack.pop();
            false
        }
    }
}

fn tieqi_prompt(state: &GameState, frame: &SkillActionFrame) -> Option<PromptKind> {
    if frame.stage != TIEQI_AWAIT_DISCARD {
        return None;
    }
    let target = frame.target?;
    let suit = u8_to_suit(frame.aux[0]);
    Some(PromptKind::SelectCards {
        min_count: 1,
        max_count: 1,
        allow_pass: true,
        selectable_cards: tieqi_matching_cards(state, target, suit),
        reason: SelectCardsReason::TieqiDiscard,
        is_combinatorial: false,
    })
}

fn tieqi_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    (frame.stage == TIEQI_AWAIT_DISCARD).then_some("SelectCards")
}

fn tieqi_validate(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    if frame.stage != TIEQI_AWAIT_DISCARD {
        return Err(ActionError::NoActivePrompt);
    }
    let Some(target) = frame.target else {
        return Err(ActionError::NoActivePrompt);
    };
    let suit = u8_to_suit(frame.aux[0]);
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

fn tieqi_apply(state: &mut GameState, frame: SkillActionFrame, action: Action) {
    if frame.stage != TIEQI_AWAIT_DISCARD {
        return;
    }
    match action {
        Action::ConfirmCards { cards } => {
            if let (Some(target), Some(&card_id)) = (frame.target, cards.first()) {
                push_move_cards(
                    state,
                    &[(card_id, Zone::DiscardPile, None)],
                    MoveReason::Discard,
                    Some(target),
                );
            }
        }
        _ => {
            if let Some(slash) = subject_slash_frame_mut(state, frame.subject_frame_idx) {
                slash.cannot_jink = true;
            }
        }
    }
}

fn tieqi_on_return(frame: &mut SkillActionFrame, ret: FrameReturn) {
    if let FrameReturn::Judge(judge_res) = ret {
        match judge_res {
            Some(res) => {
                frame.aux[0] = suit_to_u8(res.suit);
                frame.stage = TIEQI_AWAIT_DISCARD;
            }
            None => {
                frame.stage = TIEQI_DONE;
            }
        }
    }
}
