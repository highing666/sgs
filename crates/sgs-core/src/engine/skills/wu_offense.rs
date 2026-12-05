//! M2-5 Wu offense 5 generals:
//! - 界孙权: 【制衡】(`Zhiheng`), 【救援】(`Jiuyuan`)
//! - 界甘宁: 【奇袭】(`Qixi`), 【奋威】(`Fenwei`)
//! - 界黄盖: 【苦肉】(`Kurou`), 【诈降】(`Zhaxiang`)
//! - 界周瑜: 【英姿】(`Yingzi`), 【反间】(`Fanjian`)
//! - 界大乔: 【国色】(`Guose`), 【流离】(`Liuli`)

use crate::deck::card_def;
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::skills::{
    is_phase_once_used, mark_limited_skill_used, mark_phase_once_used, push_skill_action,
    seat_has_active_skill,
};
use crate::engine::{FrameReturn, combat, judge, tricks_single};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, ChooseOptionReason, PromptKind, PromptOption, RespondKind,
    SelectCardsReason, SelectTargetsReason, SkillSource, UsableSkillHint,
};
use crate::queries::{
    alive_seats_in_order, has_delayed_trick, in_attack_range, is_valid_card_target,
};
use crate::skills::{SkillId, Timing};
use crate::state::{
    BasicEffectFrame, BasicEffectKind, Frame, GameState, LoseHpFrame, MOVE_BATCH_MAX_CARDS,
    MultiTrickFrame, PhaseFrame, SkillActionFrame, SlashFrame, StackEntry,
};
use crate::types::{
    CardColor, CardId, CardKind, CardPlay, EquipSlot, FixedVec, Kingdom, MoveReason, Phase, Seat,
    Suit, Zone,
};

#[inline]
fn is_hand_or_equip(state: &GameState, seat: Seat, card_id: CardId) -> bool {
    matches!(
        state.zones.zone_of(card_id),
        Zone::Hand(s) | Zone::EquipmentZone(s, _) if s == seat
    )
}

#[inline]
fn seat_has_hand_or_equip(state: &GameState, seat: Seat) -> bool {
    !state.zones.hand(seat).is_empty()
        || EquipSlot::ALL
            .iter()
            .any(|&slot| state.zones.equip(seat, slot).is_some())
}

#[inline]
fn subject_multi_trick_frame(
    state: &GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&MultiTrickFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    if entry.interrupted {
        return None;
    }
    match &entry.frame {
        Frame::MultiTrick(f) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_multi_trick_frame_mut(
    state: &mut GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&mut MultiTrickFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.as_mut_slice().get_mut(idx)?;
    if entry.interrupted {
        return None;
    }
    match &mut entry.frame {
        Frame::MultiTrick(f) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_lose_hp_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&LoseHpFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    if entry.interrupted {
        return None;
    }
    match &entry.frame {
        Frame::LoseHp(f) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_phase_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&PhaseFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    if entry.interrupted {
        return None;
    }
    match &entry.frame {
        Frame::Phase(f) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_phase_frame_mut(
    state: &mut GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&mut PhaseFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.as_mut_slice().get_mut(idx)?;
    if entry.interrupted {
        return None;
    }
    match &mut entry.frame {
        Frame::Phase(f) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_slash_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&SlashFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    if entry.interrupted {
        return None;
    }
    match &entry.frame {
        Frame::Slash(f) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_slash_frame_mut(
    state: &mut GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&mut SlashFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.as_mut_slice().get_mut(idx)?;
    if entry.interrupted {
        return None;
    }
    match &mut entry.frame {
        Frame::Slash(f) => Some(f),
        _ => None,
    }
}

#[inline]
fn is_guose_card(state: &GameState, seat: Seat, card_id: CardId, for_use: bool) -> bool {
    let zone_ok = match state.zones.zone_of(card_id) {
        Zone::Hand(s) => {
            s == seat && (!for_use || !state.players[seat.index()].hand_cards_banned_until_turn_end)
        }
        Zone::EquipmentZone(s, _) => s == seat,
        _ => false,
    };
    zone_ok && card_def(card_id).suit == Suit::Diamond
}

fn liuli_eligible_targets(state: &GameState, owner: Seat, slash: &SlashFrame) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    for &t in alive_seats_in_order(state, owner).iter() {
        if t == owner || t == slash.user || slash.targets.contains(&t) {
            continue;
        }
        if !in_attack_range(state, owner, t) {
            continue;
        }
        if crate::engine::skills::is_card_target_immune(state, slash.user, &slash.card_play, t) {
            continue;
        }
        // Guard Kongcheng immunity cleanly even before parallel M2-4 merges.
        if seat_has_active_skill(state, t, SkillId::Kongcheng) && state.zones.hand(t).is_empty() {
            continue;
        }
        let _ = out.try_push(t);
    }
    out
}

#[inline]
fn is_qixi_card(state: &GameState, seat: Seat, card_id: CardId) -> bool {
    let zone_ok = match state.zones.zone_of(card_id) {
        Zone::Hand(s) => s == seat && !state.players[seat.index()].hand_cards_banned_until_turn_end,
        Zone::EquipmentZone(s, _) => s == seat,
        _ => false,
    };
    zone_ok && card_def(card_id).suit.color() == CardColor::Black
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
        (SkillId::Fenwei, Timing::TargetSpecified) => {
            state.players[seat.index()].hp >= 1
                && subject_multi_trick_frame(state, subject_frame_idx).is_some_and(|mt| {
                    mt.initial_target_count >= 2
                        && mt.targets.iter().any(|&t| state.players[t.index()].alive)
                })
        }
        (SkillId::Zhaxiang, Timing::AfterLoseHp) => subject_lose_hp_frame(state, subject_frame_idx)
            .is_some_and(|lh| lh.target == seat && lh.amount > 0),
        (SkillId::Yingzi, Timing::PhaseDrawCount) => subject_phase_frame(state, subject_frame_idx)
            .is_some_and(|pf| pf.seat == seat && pf.phase == Phase::Draw),
        (SkillId::Liuli, Timing::TargetConfirmed) => {
            seat_has_hand_or_equip(state, seat)
                && subject_slash_frame(state, subject_frame_idx).is_some_and(|slash| {
                    !slash.cancel_current_target
                        && !slash.target_transferred
                        && slash.targets.get(usize::from(slash.target_idx)) == Some(&seat)
                        && !liuli_eligible_targets(state, seat, slash).is_empty()
                })
        }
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
        (SkillId::Zhaxiang, Timing::AfterLoseHp) => subject_lose_hp_frame(state, subject_frame_idx)
            .filter(|lh| lh.target == seat)
            .map_or(1, |lh| lh.amount.max(1)),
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
        (SkillId::Fenwei, Timing::TargetSpecified) => {
            let mut eligible = FixedVec::<Seat, 8>::new();
            if let Some(mt) = subject_multi_trick_frame(state, subject_frame_idx) {
                for &t in mt.targets.iter() {
                    if state.players[t.index()].alive {
                        let _ = eligible.try_push(t);
                    }
                }
            }
            let max_count = (state.players[seat.index()].hp.max(0) as u8).min(eligible.len() as u8);
            if max_count >= 1 {
                mark_limited_skill_used(state, seat, SkillId::Fenwei);
                push_skill_action(
                    state,
                    SkillActionFrame {
                        skill_id: SkillId::Fenwei,
                        owner: seat,
                        stage: 0,
                        subject_frame_idx,
                        aux: [max_count, 0, 0, 0],
                        targets: eligible,
                        ..Default::default()
                    },
                );
            }
        }
        (SkillId::Zhaxiang, Timing::AfterLoseHp) => {
            if state.active_turn_seat == seat && state.active_phase == Some(Phase::Play) {
                state.players[seat.index()].zhaxiang_slash_bonus = state.players[seat.index()]
                    .zhaxiang_slash_bonus
                    .saturating_add(1);
            }
            push_draw_cards(state, seat, 3, sink);
        }
        (SkillId::Yingzi, Timing::PhaseDrawCount) => {
            if let Some(pf) = subject_phase_frame_mut(state, subject_frame_idx) {
                pf.draw_count = pf.draw_count.saturating_add(1);
            }
        }
        (SkillId::Liuli, Timing::TargetConfirmed) => {
            if let Some(slash) = subject_slash_frame(state, subject_frame_idx) {
                let eligible = liuli_eligible_targets(state, seat, slash);
                if !eligible.is_empty() {
                    push_skill_action(
                        state,
                        SkillActionFrame {
                            skill_id: SkillId::Liuli,
                            owner: seat,
                            stage: 0,
                            subject_frame_idx,
                            targets: eligible,
                            ..Default::default()
                        },
                    );
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn collect_conversion_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    if seat_has_active_skill(state, seat, SkillId::Qixi) {
        let mut any_black = None;
        for &c in state.zones.hand(seat) {
            if is_qixi_card(state, seat, c) {
                any_black = Some(c);
                break;
            }
        }
        if any_black.is_none() {
            for slot in EquipSlot::ALL {
                if let Some(c) = state.zones.equip(seat, slot)
                    && is_qixi_card(state, seat, c)
                {
                    any_black = Some(c);
                    break;
                }
            }
        }
        if let Some(c) = any_black {
            let play = CardPlay::from_virtual(CardKind::Dismantlement, &[c], Some(SkillId::Qixi));
            if alive_seats_in_order(state, seat)
                .iter()
                .copied()
                .any(|t| is_valid_card_target(state, seat, &play, t))
            {
                hints.push(UsableSkillHint {
                    skill_id: SkillId::Qixi,
                    source: SkillSource::General,
                    equip_slot: None,
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_conversion_use(
    state: &GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: &[CardId],
    targets: &[Seat],
    as_card: Option<CardKind>,
    recast: bool,
) -> Option<Result<(), ActionError>> {
    match skill_id {
        SkillId::Qixi => {
            if !seat_has_active_skill(state, actor, SkillId::Qixi) {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Qixi)));
            }
            if recast {
                return Some(Err(ActionError::InvalidCardSelection(
                    "Qixi Dismantlement cannot be recasted".into(),
                )));
            }
            if let Some(k) = as_card
                && k != CardKind::Dismantlement
            {
                return Some(Err(ActionError::InvalidCardSelection(format!(
                    "Qixi only converts into Dismantlement, got {k:?}"
                ))));
            }
            if cards.len() != 1 {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 1,
                    actual: cards.len() as u8,
                }));
            }
            if !is_qixi_card(state, actor, cards[0]) {
                return Some(Err(ActionError::InvalidCardSelection(format!(
                    "Qixi requires a black Hand or EquipmentZone card, got {:?}",
                    cards[0]
                ))));
            }
            if targets.len() != 1 {
                return Some(Err(ActionError::InvalidTargetSelection(format!(
                    "Qixi Dismantlement requires 1 target, got {}",
                    targets.len()
                ))));
            }
            let play = CardPlay::from_virtual(CardKind::Dismantlement, cards, Some(SkillId::Qixi));
            if !is_valid_card_target(state, actor, &play, targets[0]) {
                return Some(Err(ActionError::InvalidTargetSelection(format!(
                    "{:?} is not a valid Qixi Dismantlement target",
                    targets[0]
                ))));
            }
            Some(Ok(()))
        }
        SkillId::Guose => {
            if recast {
                return Some(Err(ActionError::InvalidCardSelection(
                    "Guose Indulgence cannot be recasted".into(),
                )));
            }
            if let Some(k) = as_card
                && k != CardKind::Indulgence
            {
                return Some(Err(ActionError::InvalidCardSelection(format!(
                    "Guose only converts into Indulgence, got {k:?}"
                ))));
            }
            validate_active_skill(state, actor, SkillId::Guose, cards, targets, Some(0))
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_conversion_use<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: Vec<CardId>,
    targets: Vec<Seat>,
    _recast: bool,
    sink: &mut S,
) -> bool {
    match skill_id {
        SkillId::Qixi => {
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Qixi,
                timing: Timing::CardUsing,
            });
            let play = CardPlay::from_virtual(CardKind::Dismantlement, &cards, Some(SkillId::Qixi));
            tricks_single::apply_play_phase_single_trick(state, actor, play, &targets, sink);
            true
        }
        SkillId::Guose => {
            apply_active_skill(state, actor, SkillId::Guose, cards, targets, Some(0), sink)
        }
        _ => false,
    }
}

pub(crate) fn enumerate_conversion_play(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if !seat_has_active_skill(state, seat, SkillId::Qixi) {
        return;
    }
    let mut black_cards: Vec<CardId> = state
        .zones
        .hand(seat)
        .iter()
        .copied()
        .filter(|&c| is_qixi_card(state, seat, c))
        .collect();
    for slot in EquipSlot::ALL {
        if let Some(c) = state.zones.equip(seat, slot)
            && is_qixi_card(state, seat, c)
        {
            black_cards.push(c);
        }
    }
    if black_cards.is_empty() {
        return;
    }
    let mut added = 0usize;
    'outer: for &c in &black_cards {
        let play = CardPlay::from_virtual(CardKind::Dismantlement, &[c], Some(SkillId::Qixi));
        for &t in alive_seats_in_order(state, seat).iter() {
            if is_valid_card_target(state, seat, &play, t) {
                out.push(Action::UseCard {
                    cards: vec![c],
                    targets: vec![t],
                    as_card: Some(CardKind::Dismantlement),
                    recast: false,
                    skill_id: Some(SkillId::Qixi),
                });
                added += 1;
                if added >= 32 {
                    break 'outer;
                }
            }
        }
    }
}

pub(crate) fn validate_conversion_response(
    _state: &GameState,
    _seat: Seat,
    _skill_id: SkillId,
    _respond_kind: RespondKind,
    _required_cards: &[CardKind],
    _cards: &[CardId],
    _as_card: Option<CardKind>,
) -> Option<Result<(), ActionError>> {
    None
}

pub(crate) fn enumerate_conversion_response(
    _state: &GameState,
    _seat: Seat,
    _respond_kind: RespondKind,
    _required_cards: &[CardKind],
    _out: &mut Vec<Action>,
) {
}

pub(crate) fn collect_active_skill_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    if seat_has_active_skill(state, seat, SkillId::Zhiheng)
        && !is_phase_once_used(state, seat, SkillId::Zhiheng)
        && seat_has_hand_or_equip(state, seat)
    {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Zhiheng,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if seat_has_active_skill(state, seat, SkillId::Kurou)
        && !is_phase_once_used(state, seat, SkillId::Kurou)
        && seat_has_hand_or_equip(state, seat)
    {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Kurou,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if seat_has_active_skill(state, seat, SkillId::Fanjian)
        && !is_phase_once_used(state, seat, SkillId::Fanjian)
        && !state.zones.hand(seat).is_empty()
        && alive_seats_in_order(state, seat).iter().any(|&t| t != seat)
    {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Fanjian,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if seat_has_active_skill(state, seat, SkillId::Guose)
        && !is_phase_once_used(state, seat, SkillId::Guose)
    {
        let mut any_use_diamond = None;
        let mut any_discard_diamond = false;
        for &c in state.zones.hand(seat) {
            if is_guose_card(state, seat, c, false) {
                any_discard_diamond = true;
            }
            if any_use_diamond.is_none() && is_guose_card(state, seat, c, true) {
                any_use_diamond = Some(c);
            }
        }
        for slot in EquipSlot::ALL {
            if let Some(c) = state.zones.equip(seat, slot)
                && is_guose_card(state, seat, c, false)
            {
                any_discard_diamond = true;
                if any_use_diamond.is_none() {
                    any_use_diamond = Some(c);
                }
            }
        }
        let can_mode0 = any_use_diamond.is_some_and(|c| {
            let play = CardPlay::from_virtual(CardKind::Indulgence, &[c], Some(SkillId::Guose));
            alive_seats_in_order(state, seat)
                .iter()
                .copied()
                .any(|t| is_valid_card_target(state, seat, &play, t))
        });
        let can_mode1 = any_discard_diamond
            && alive_seats_in_order(state, seat)
                .iter()
                .copied()
                .any(|t| has_delayed_trick(state, t, CardKind::Indulgence));
        if can_mode0 || can_mode1 {
            hints.push(UsableSkillHint {
                skill_id: SkillId::Guose,
                source: SkillSource::General,
                equip_slot: None,
            });
        }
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
        SkillId::Zhiheng => {
            if !seat_has_active_skill(state, actor, SkillId::Zhiheng)
                || is_phase_once_used(state, actor, SkillId::Zhiheng)
            {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Zhiheng)));
            }
            if option.is_some() {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Zhiheng)));
            }
            if !targets.is_empty() {
                return Some(Err(ActionError::InvalidTargetSelection(
                    "Zhiheng takes no targets".into(),
                )));
            }
            if cards.is_empty() {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 160,
                    actual: 0,
                }));
            }
            for (i, &c) in cards.iter().enumerate() {
                if cards[..i].contains(&c) {
                    return Some(Err(ActionError::DuplicateCard(c)));
                }
                if !is_hand_or_equip(state, actor, c) {
                    return Some(Err(ActionError::InvalidCardSelection(format!(
                        "Zhiheng card {c:?} must be in {actor:?}'s Hand or EquipmentZone"
                    ))));
                }
            }
            Some(Ok(()))
        }
        SkillId::Kurou => {
            if !seat_has_active_skill(state, actor, SkillId::Kurou)
                || is_phase_once_used(state, actor, SkillId::Kurou)
            {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Kurou)));
            }
            if option.is_some() {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Kurou)));
            }
            if !targets.is_empty() {
                return Some(Err(ActionError::InvalidTargetSelection(
                    "Kurou takes no targets".into(),
                )));
            }
            if cards.len() != 1 {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 1,
                    actual: cards.len() as u8,
                }));
            }
            if !is_hand_or_equip(state, actor, cards[0]) {
                return Some(Err(ActionError::InvalidCardSelection(format!(
                    "Kurou card {:?} must be in {actor:?}'s Hand or EquipmentZone",
                    cards[0]
                ))));
            }
            Some(Ok(()))
        }
        SkillId::Fanjian => {
            if !seat_has_active_skill(state, actor, SkillId::Fanjian)
                || is_phase_once_used(state, actor, SkillId::Fanjian)
            {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Fanjian)));
            }
            if option.is_some() {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Fanjian)));
            }
            if cards.len() != 1 {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 1,
                    actual: cards.len() as u8,
                }));
            }
            if state.zones.zone_of(cards[0]) != Zone::Hand(actor) {
                return Some(Err(ActionError::InvalidCardSelection(format!(
                    "Fanjian card {:?} must be in {actor:?}'s Hand",
                    cards[0]
                ))));
            }
            if targets.len() != 1 {
                return Some(Err(ActionError::InvalidTargetSelection(format!(
                    "Fanjian requires 1 target, got {}",
                    targets.len()
                ))));
            }
            let target = targets[0];
            if target == actor || !state.players[target.index()].alive {
                return Some(Err(ActionError::InvalidTargetSelection(format!(
                    "{target:?} is not a valid Fanjian target for {actor:?}"
                ))));
            }
            Some(Ok(()))
        }
        SkillId::Guose => {
            if !seat_has_active_skill(state, actor, SkillId::Guose)
                || is_phase_once_used(state, actor, SkillId::Guose)
            {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Guose)));
            }
            let mode = option.unwrap_or(0);
            if mode > 1 {
                return Some(Err(ActionError::InvalidOptionIndex(mode)));
            }
            if cards.len() != 1 {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 1,
                    actual: cards.len() as u8,
                }));
            }
            if !is_guose_card(state, actor, cards[0], mode == 0) {
                return Some(Err(ActionError::InvalidCardSelection(format!(
                    "Guose requires a Diamond Hand or EquipmentZone card, got {:?}",
                    cards[0]
                ))));
            }
            if targets.len() != 1 {
                return Some(Err(ActionError::InvalidTargetSelection(format!(
                    "Guose requires 1 target, got {}",
                    targets.len()
                ))));
            }
            let target = targets[0];
            if mode == 0 {
                let play =
                    CardPlay::from_virtual(CardKind::Indulgence, cards, Some(SkillId::Guose));
                if !is_valid_card_target(state, actor, &play, target) {
                    return Some(Err(ActionError::InvalidTargetSelection(format!(
                        "{target:?} is not a valid Guose Indulgence target"
                    ))));
                }
            } else if !state.players[target.index()].alive
                || !has_delayed_trick(state, target, CardKind::Indulgence)
            {
                return Some(Err(ActionError::InvalidTargetSelection(format!(
                    "{target:?} has no Indulgence in JudgeZone for Guose Mode 1"
                ))));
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
    option: Option<u8>,
    sink: &mut S,
) -> bool {
    match skill_id {
        SkillId::Zhiheng => {
            mark_phase_once_used(state, actor, SkillId::Zhiheng);
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Zhiheng,
                timing: Timing::PhasePlayStart,
            });
            let initial_hand_count = state.zones.hand(actor).len();
            let discarded_hand_count = cards
                .iter()
                .filter(|&&c| state.zones.zone_of(c) == Zone::Hand(actor))
                .count();
            let bonus =
                usize::from(initial_hand_count >= 1 && discarded_hand_count == initial_hand_count);
            let draw_count = cards.len().saturating_add(bonus).min(usize::from(u8::MAX)) as u8;

            // LIFO order: push Draw effect first (runs after discard completes & can reshuffle
            // discarded cards), then push discard moves on top (runs first).
            state
                .stack
                .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                    actor,
                    target: actor,
                    kind: BasicEffectKind::Draw { count: draw_count },
                    cards: FixedVec::new(),
                    card_play: CardPlay::default(),
                    from_hand: false,
                })));
            for chunk in cards.chunks(MOVE_BATCH_MAX_CARDS).rev() {
                let mut moves =
                    FixedVec::<(CardId, Zone, Option<CardKind>), MOVE_BATCH_MAX_CARDS>::new();
                for &c in chunk {
                    moves.push((c, Zone::DiscardPile, None));
                }
                push_move_cards(state, moves.as_slice(), MoveReason::Discard, Some(actor));
            }
            true
        }
        SkillId::Kurou => {
            mark_phase_once_used(state, actor, SkillId::Kurou);
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Kurou,
                timing: Timing::PhasePlayStart,
            });
            // LIFO order: push LoseHp first (runs AFTER discard completes — e.g. discarding
            // SilverLion heals 1 HP before LoseHp!), then push discard move on top (runs first).
            combat::push_lose_hp(state, actor, 1);
            push_move_cards(
                state,
                &[(cards[0], Zone::DiscardPile, None)],
                MoveReason::Discard,
                Some(actor),
            );
            true
        }
        SkillId::Fanjian => {
            mark_phase_once_used(state, actor, SkillId::Fanjian);
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Fanjian,
                timing: Timing::PhasePlayStart,
            });
            let shown = cards[0];
            let target = targets[0];
            let def = card_def(shown);
            sink.emit(GameEvent::CardShown {
                seat: actor,
                card_id: shown,
                suit: def.suit,
                rank: def.rank,
            });
            // LIFO order: push SkillActionFrame(Fanjian) first (runs AFTER target receives `shown`),
            // then push Give move on top (runs first).
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Fanjian,
                    owner: actor,
                    stage: 0,
                    target: Some(target),
                    card: Some(shown),
                    ..Default::default()
                },
            );
            push_move_cards(
                state,
                &[(shown, Zone::Hand(target), None)],
                MoveReason::Obtain,
                Some(actor),
            );
            true
        }
        SkillId::Guose => {
            mark_phase_once_used(state, actor, SkillId::Guose);
            let mode = option.unwrap_or(0);
            let card = cards[0];
            let target = targets[0];
            if mode == 0 {
                sink.emit(GameEvent::SkillTriggered {
                    seat: actor,
                    skill_id: SkillId::Guose,
                    timing: Timing::CardUsing,
                });
                // LIFO: push Draw(1) first (runs SECOND), then place virtual Indulgence (runs FIRST).
                state
                    .stack
                    .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                        actor,
                        target: actor,
                        kind: BasicEffectKind::Draw { count: 1 },
                        cards: FixedVec::new(),
                        card_play: CardPlay::default(),
                        from_hand: false,
                    })));
                let play =
                    CardPlay::from_virtual(CardKind::Indulgence, &[card], Some(SkillId::Guose));
                judge::apply_play_phase_delayed_trick(state, actor, play, &[target], sink);
            } else {
                sink.emit(GameEvent::SkillTriggered {
                    seat: actor,
                    skill_id: SkillId::Guose,
                    timing: Timing::PhasePlayStart,
                });
                let indulgence_card = state
                    .zones
                    .judge_zone(target)
                    .iter()
                    .find(|jc| jc.virtual_as == CardKind::Indulgence)
                    .map(|jc| jc.card_id);
                // LIFO: 3rd = Draw(1), 2nd = discard target's Indulgence (unnullifiable), 1st = discard Diamond cost.
                state
                    .stack
                    .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                        actor,
                        target: actor,
                        kind: BasicEffectKind::Draw { count: 1 },
                        cards: FixedVec::new(),
                        card_play: CardPlay::default(),
                        from_hand: false,
                    })));
                if let Some(ind_id) = indulgence_card {
                    push_move_cards(
                        state,
                        &[(ind_id, Zone::DiscardPile, None)],
                        MoveReason::Discard,
                        Some(actor),
                    );
                }
                push_move_cards(
                    state,
                    &[(card, Zone::DiscardPile, None)],
                    MoveReason::Discard,
                    Some(actor),
                );
            }
            true
        }
        _ => false,
    }
}

pub(crate) fn enumerate_active_skill_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if seat_has_active_skill(state, seat, SkillId::Zhiheng)
        && !is_phase_once_used(state, seat, SkillId::Zhiheng)
    {
        let hand = state.zones.hand(seat);
        let mut equips = FixedVec::<CardId, 4>::new();
        for slot in EquipSlot::ALL {
            if let Some(c) = state.zones.equip(seat, slot) {
                equips.push(c);
            }
        }
        if !hand.is_empty() || !equips.is_empty() {
            let mut candidates: Vec<Vec<CardId>> = Vec::new();
            let mut push_unique = |subset: Vec<CardId>| {
                if !subset.is_empty() && candidates.len() < 16 && !candidates.contains(&subset) {
                    candidates.push(subset);
                }
            };
            // Key boundary: full hand (hits +1 extra draw bonus!)
            if !hand.is_empty() {
                push_unique(hand.to_vec());
            }
            // Key boundary: full hand + all equips
            if !equips.is_empty() {
                let mut all = hand.to_vec();
                all.extend_from_slice(equips.as_slice());
                push_unique(all);
            }
            // Key boundary: 2-card hand subset
            if hand.len() >= 2 {
                push_unique(vec![hand[0], hand[1]]);
            }
            // Single hand cards (bounded)
            for &c in hand.iter().take(6) {
                push_unique(vec![c]);
            }
            // Single equip cards
            for &c in equips.iter() {
                push_unique(vec![c]);
            }
            // Full hand + first equip (when >=2 equips)
            if !hand.is_empty() && equips.len() >= 2 {
                let mut combo = hand.to_vec();
                combo.push(equips.as_slice()[0]);
                push_unique(combo);
            }
            for cards in candidates {
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Zhiheng,
                    cards,
                    targets: Vec::new(),
                    option: None,
                });
            }
        }
    }

    if seat_has_active_skill(state, seat, SkillId::Kurou)
        && !is_phase_once_used(state, seat, SkillId::Kurou)
    {
        let mut added = 0usize;
        for &c in state.zones.hand(seat) {
            if added >= 12 {
                break;
            }
            out.push(Action::UseActiveSkill {
                skill_id: SkillId::Kurou,
                cards: vec![c],
                targets: Vec::new(),
                option: None,
            });
            added += 1;
        }
        for slot in EquipSlot::ALL {
            if added >= 16 {
                break;
            }
            if let Some(c) = state.zones.equip(seat, slot) {
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Kurou,
                    cards: vec![c],
                    targets: Vec::new(),
                    option: None,
                });
                added += 1;
            }
        }
    }

    if seat_has_active_skill(state, seat, SkillId::Fanjian)
        && !is_phase_once_used(state, seat, SkillId::Fanjian)
    {
        let mut added = 0usize;
        'fanjian: for &c in state.zones.hand(seat) {
            for &t in alive_seats_in_order(state, seat).iter() {
                if t == seat {
                    continue;
                }
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Fanjian,
                    cards: vec![c],
                    targets: vec![t],
                    option: None,
                });
                added += 1;
                if added >= 24 {
                    break 'fanjian;
                }
            }
        }
    }

    if seat_has_active_skill(state, seat, SkillId::Guose)
        && !is_phase_once_used(state, seat, SkillId::Guose)
    {
        let mut diamond_cards: Vec<CardId> = state
            .zones
            .hand(seat)
            .iter()
            .copied()
            .filter(|&c| is_guose_card(state, seat, c, false))
            .collect();
        for slot in EquipSlot::ALL {
            if let Some(c) = state.zones.equip(seat, slot)
                && is_guose_card(state, seat, c, false)
            {
                diamond_cards.push(c);
            }
        }
        let mut added = 0usize;
        // Mode 1 (discard Indulgence from any JudgeZone incl. self) first so AI/sim always sees it
        'guose_m1: for &c in &diamond_cards {
            for &t in alive_seats_in_order(state, seat).iter() {
                if has_delayed_trick(state, t, CardKind::Indulgence) {
                    out.push(Action::UseActiveSkill {
                        skill_id: SkillId::Guose,
                        cards: vec![c],
                        targets: vec![t],
                        option: Some(1),
                    });
                    added += 1;
                    if added >= 12 {
                        break 'guose_m1;
                    }
                }
            }
        }
        // Mode 0 (use Diamond as Indulgence)
        'guose_m0: for &c in &diamond_cards {
            if !is_guose_card(state, seat, c, true) {
                continue;
            }
            let play = CardPlay::from_virtual(CardKind::Indulgence, &[c], Some(SkillId::Guose));
            for &t in alive_seats_in_order(state, seat).iter() {
                if is_valid_card_target(state, seat, &play, t) {
                    out.push(Action::UseActiveSkill {
                        skill_id: SkillId::Guose,
                        cards: vec![c],
                        targets: vec![t],
                        option: Some(0),
                    });
                    added += 1;
                    if added >= 24 {
                        break 'guose_m0;
                    }
                }
            }
        }
    }
}

pub(crate) fn step_skill_action<S: EventSink>(state: &mut GameState, _sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::SkillAction(frame) = top.frame else {
        return false;
    };
    match frame.skill_id {
        SkillId::Fenwei => {
            if !state.players[frame.owner.index()].alive
                || frame.targets.is_empty()
                || frame.aux[0] == 0
            {
                state.stack.pop();
                return false;
            }
            state.open_decision(frame.owner);
            true
        }
        SkillId::Fanjian => {
            let Some(target) = frame.target else {
                state.stack.pop();
                return false;
            };
            if !state.players[target.index()].alive {
                state.stack.pop();
                return false;
            }
            state.open_decision(target);
            true
        }
        SkillId::Liuli => {
            if !state.players[frame.owner.index()].alive
                || !seat_has_hand_or_equip(state, frame.owner)
            {
                state.stack.pop();
                return false;
            }
            match frame.stage {
                0 => {
                    if frame.targets.is_empty() {
                        state.stack.pop();
                        return false;
                    }
                    state.open_decision(frame.owner);
                    true
                }
                1 => {
                    if frame.target.is_none() {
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
        SkillId::Fenwei => Some(PromptKind::SelectTargets {
            min_count: 1,
            max_count: frame.aux[0],
            allow_pass: false,
            eligible_targets: frame.targets.as_slice().to_vec(),
            reason: SelectTargetsReason::CancelTarget,
        }),
        SkillId::Fanjian => Some(PromptKind::ChooseOption {
            reason: ChooseOptionReason::FanjianChoice,
            options: vec![
                PromptOption {
                    index: 0,
                    key: "show_and_discard_suit".into(),
                },
                PromptOption {
                    index: 1,
                    key: "lose_hp".into(),
                },
            ],
        }),
        SkillId::Liuli => match frame.stage {
            0 => Some(PromptKind::SelectTargets {
                min_count: 1,
                max_count: 1,
                allow_pass: true,
                eligible_targets: frame.targets.as_slice().to_vec(),
                reason: SelectTargetsReason::TransferTarget,
            }),
            1 => {
                let mut selectable_cards = state.zones.hand(frame.owner).to_vec();
                for slot in EquipSlot::ALL {
                    if let Some(c) = state.zones.equip(frame.owner, slot) {
                        selectable_cards.push(c);
                    }
                }
                Some(PromptKind::SelectCards {
                    min_count: 1,
                    max_count: 1,
                    allow_pass: true,
                    selectable_cards,
                    reason: SelectCardsReason::LiuliDiscard,
                    is_combinatorial: false,
                })
            }
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn skill_action_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    match frame.skill_id {
        SkillId::Fenwei => Some("SelectTargets"),
        SkillId::Fanjian => Some("ChooseOption"),
        SkillId::Liuli => match frame.stage {
            0 => Some("SelectTargets"),
            1 => Some("SelectCards"),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn validate_skill_action(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match frame.skill_id {
        SkillId::Fenwei => match action {
            Action::Pass => Err(ActionError::PassNotAllowed),
            Action::ConfirmTargets { targets } => {
                let len = targets.len();
                let max = usize::from(frame.aux[0]);
                if len < 1 || len > max {
                    return Err(ActionError::InvalidTargetSelection(
                        "Fenwei target count out of range".into(),
                    ));
                }
                for (i, &t) in targets.iter().enumerate() {
                    if targets[..i].contains(&t) || !frame.targets.contains(&t) {
                        return Err(ActionError::InvalidTargetSelection(format!(
                            "invalid Fenwei target {t:?}"
                        )));
                    }
                }
                Ok(())
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        SkillId::Fanjian => match action {
            Action::SelectOption { option_index } if *option_index < 2 => Ok(()),
            Action::SelectOption { option_index } => {
                Err(ActionError::InvalidOptionIndex(*option_index))
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        SkillId::Liuli => match frame.stage {
            0 => match action {
                Action::Pass => Ok(()),
                Action::ConfirmTargets { targets } => {
                    if targets.len() != 1 {
                        return Err(ActionError::InvalidTargetSelection(
                            "Liuli requires exactly 1 target".into(),
                        ));
                    }
                    if !frame.targets.contains(&targets[0]) {
                        return Err(ActionError::InvalidTargetSelection(format!(
                            "invalid Liuli target {:?}",
                            targets[0]
                        )));
                    }
                    Ok(())
                }
                _ => Err(ActionError::WrongActionForPrompt),
            },
            1 => match action {
                Action::Pass => Ok(()),
                Action::ConfirmCards { cards } => {
                    if cards.len() != 1 {
                        return Err(ActionError::CardCountOutOfRange {
                            min: 1,
                            max: 1,
                            actual: cards.len() as u8,
                        });
                    }
                    if !is_hand_or_equip(state, frame.owner, cards[0]) {
                        return Err(ActionError::InvalidCardSelection(format!(
                            "Liuli discard card {:?} must be in {:?}'s Hand or EquipmentZone",
                            cards[0], frame.owner
                        )));
                    }
                    Ok(())
                }
                _ => Err(ActionError::WrongActionForPrompt),
            },
            _ => Err(ActionError::NoActivePrompt),
        },
        _ => Err(ActionError::NoActivePrompt),
    }
}

pub(crate) fn apply_skill_action<S: EventSink>(
    state: &mut GameState,
    _actor: Seat,
    action: Action,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::SkillAction(mut frame) = top.frame else {
        return;
    };
    match frame.skill_id {
        SkillId::Fenwei => {
            state.stack.pop();
            if let Action::ConfirmTargets { targets: canceled } = action
                && let Some(mt) = subject_multi_trick_frame_mut(state, frame.subject_frame_idx)
            {
                let mut remaining = FixedVec::<Seat, 8>::new();
                for &t in mt.targets.iter() {
                    if !canceled.contains(&t) {
                        remaining.push(t);
                    }
                }
                mt.targets = remaining;
            }
        }
        SkillId::Fanjian => {
            state.stack.pop();
            let Some(target) = frame.target else {
                return;
            };
            if !state.players[target.index()].alive {
                return;
            }
            if let Action::SelectOption { option_index } = action {
                if option_index == 0 {
                    let Some(shown_card) = frame.card else {
                        return;
                    };
                    let suit = card_def(shown_card).suit;
                    // Show ALL hand cards of target (CardShown), then batch-discard all cards
                    // of matching suit from Hand and EquipmentZone (NEVER JudgeZone).
                    let mut to_discard = FixedVec::<(CardId, Zone, Option<CardKind>), 44>::new();
                    for &c in state.zones.hand(target) {
                        let d = card_def(c);
                        sink.emit(GameEvent::CardShown {
                            seat: target,
                            card_id: c,
                            suit: d.suit,
                            rank: d.rank,
                        });
                        if d.suit == suit {
                            let _ = to_discard.try_push((c, Zone::DiscardPile, None));
                        }
                    }
                    for slot in EquipSlot::ALL {
                        if let Some(c) = state.zones.equip(target, slot)
                            && card_def(c).suit == suit
                        {
                            let _ = to_discard.try_push((c, Zone::DiscardPile, None));
                        }
                    }
                    if !to_discard.is_empty() {
                        push_move_cards(
                            state,
                            to_discard.as_slice(),
                            MoveReason::Discard,
                            Some(target),
                        );
                    }
                } else {
                    combat::push_lose_hp(state, target, 1);
                }
            }
        }
        SkillId::Liuli => match frame.stage {
            0 => match action {
                Action::ConfirmTargets { targets } => {
                    frame.target = Some(targets[0]);
                    frame.stage = 1;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SkillAction(frame);
                    }
                }
                _ => {
                    state.stack.pop();
                }
            },
            1 => {
                state.stack.pop();
                if let Action::ConfirmCards { cards } = action
                    && let Some(new_target) = frame.target
                {
                    if let Some(slash) = subject_slash_frame_mut(state, frame.subject_frame_idx) {
                        let idx = usize::from(slash.target_idx);
                        if idx < slash.targets.len() {
                            slash.targets.as_mut_slice()[idx] = new_target;
                            slash.target_transferred = true;
                        }
                    }
                    push_move_cards(
                        state,
                        &[(cards[0], Zone::DiscardPile, None)],
                        MoveReason::Discard,
                        Some(frame.owner),
                    );
                }
            }
            _ => {
                state.stack.pop();
            }
        },
        _ => {
            state.stack.pop();
        }
    }
}

pub(crate) fn on_skill_action_return<S: EventSink>(
    _state: &mut GameState,
    _parent_idx: usize,
    _ret: FrameReturn,
    _sink: &mut S,
) {
}

pub(crate) fn cleanup_skill_action<S: EventSink>(
    _state: &mut GameState,
    _frame: SkillActionFrame,
    _sink: &mut S,
) {
}

pub(crate) fn hand_limit_base_override(state: &GameState, seat: Seat) -> Option<i16> {
    seat_has_active_skill(state, seat, SkillId::Yingzi)
        .then(|| i16::from(state.players[seat.index()].max_hp))
}

pub(crate) fn slash_quota_bonus(state: &GameState, seat: Seat) -> u8 {
    state.players[seat.index()].zhaxiang_slash_bonus
}

pub(crate) fn slash_ignores_distance(state: &GameState, user: Seat, play: &CardPlay) -> bool {
    state.players[user.index()].zhaxiang_slash_bonus > 0
        && play.kind.is_slash()
        && play.color == CardColor::Red
}

pub(crate) fn peach_heal_bonus(state: &GameState, actor: Seat, target: Seat) -> u8 {
    if actor != target
        && state.players[actor.index()].alive
        && state.players[actor.index()].kingdom == Kingdom::Wu
        && seat_has_active_skill(state, target, SkillId::Jiuyuan)
    {
        1
    } else {
        0
    }
}

pub(crate) fn is_slash_undodgeable(
    state: &GameState,
    user: Seat,
    _target: Seat,
    play: &CardPlay,
) -> bool {
    state.players[user.index()].zhaxiang_slash_bonus > 0
        && play.kind.is_slash()
        && play.color == CardColor::Red
}
