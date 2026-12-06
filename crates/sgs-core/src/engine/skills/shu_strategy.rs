//! M2-4 Shu strategy 4 generals:
//! 标诸葛亮 (Guanxing, Kongcheng), 界黄月英 (Jizhi, Qicai),
//! 卧龙诸葛亮 (Bazhen, Huoji, Kanpo), 庞统 (Lianhuan, Niepan).

use crate::deck::card_def;
use crate::engine::FrameReturn;
use crate::engine::movement::{push_draw_cards, push_move_cards, reshuffle_discard_into_draw_pile};
use crate::engine::skills::{
    mark_limited_skill_used, push_skill_action, seat_has_active_skill, subject_dying_frame,
    subject_phase_frame,
};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{Action, ActionError, CardView, PromptKind, SelectCardsReason};
use crate::skills::{SkillId, Timing};
use crate::state::{Frame, GameState, MOVE_BATCH_MAX_CARDS, SkillActionFrame};
use crate::types::{
    CardCategory, CardId, CardKind, CardMask, CardPlay, EquipSlot, FixedVec, MoveReason, Phase,
    Seat, Zone,
};

#[inline]
fn is_normal_trick_use_by(state: &GameState, subject_frame_idx: Option<u8>, seat: Seat) -> bool {
    let Some(idx) = subject_frame_idx.map(usize::from) else {
        return false;
    };
    let Some(entry) = state.stack.get(idx) else {
        return false;
    };
    if entry.interrupted {
        return false;
    }
    match &entry.frame {
        Frame::SingleTrick(f) => {
            f.user == seat && f.card_play.kind.category() == CardCategory::Trick
        }
        Frame::MultiTrick(f) => {
            f.user == seat && f.card_play.kind.category() == CardCategory::Trick
        }
        Frame::Nullify(f) => f.last_user == Some(seat),
        _ => false,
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
        (SkillId::Guanxing, Timing::PhasePrepareStart) => {
            subject_phase_frame(state, subject_frame_idx)
                .is_some_and(|p| p.seat == seat && p.phase == Phase::Prepare)
                && (!state.zones.draw_pile.is_empty() || !state.zones.discard_pile.is_empty())
        }
        (SkillId::Jizhi, Timing::CardUsing) => {
            is_normal_trick_use_by(state, subject_frame_idx, seat)
        }
        (SkillId::Niepan, Timing::Dying) => subject_dying_frame(state, subject_frame_idx)
            .is_some_and(|d| d.dying_seat == seat && state.players[seat.index()].hp <= 0),
        _ => false,
    }
}

pub(crate) fn trigger_max_repeats(
    _state: &GameState,
    _seat: Seat,
    _skill_id: SkillId,
    _timing: Timing,
    _move_batch_idx: Option<u8>,
    _subject_frame_idx: Option<u8>,
) -> u8 {
    1
}

pub(crate) fn execute_trigger_skill<S: EventSink>(
    state: &mut GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    _move_batch_idx: Option<u8>,
    _subject_frame_idx: Option<u8>,
    sink: &mut S,
) {
    match (skill_id, timing) {
        (SkillId::Guanxing, Timing::PhasePrepareStart) => {
            let count = state.players.iter().filter(|p| p.alive).count().min(5);
            if state.zones.draw_pile.len() < count && !state.zones.discard_pile.is_empty() {
                reshuffle_discard_into_draw_pile(state, sink);
            }
            let actual = count.min(state.zones.draw_pile.len());
            if actual == 0 {
                return;
            }
            let mut pool = FixedVec::<CardId, 8>::new();
            for &c in &state.zones.draw_pile.as_slice()[..actual] {
                let _ = pool.try_push(c);
            }
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Guanxing,
                    owner: seat,
                    stage: 0,
                    pool,
                    ..SkillActionFrame::default()
                },
            );
        }
        (SkillId::Jizhi, Timing::CardUsing) => {
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Jizhi,
                    owner: seat,
                    stage: 0,
                    ..SkillActionFrame::default()
                },
            );
        }
        (SkillId::Niepan, Timing::Dying) => {
            mark_limited_skill_used(state, seat, SkillId::Niepan);
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Niepan,
                    owner: seat,
                    stage: 0,
                    ..SkillActionFrame::default()
                },
            );
        }
        _ => {}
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
        SkillId::Guanxing => {
            if !state.players[frame.owner.index()].alive || frame.pool.is_empty() {
                state.stack.pop();
                return false;
            }
            state.open_decision(frame.owner);
            true
        }
        SkillId::Jizhi => match frame.stage {
            0 => {
                if !state.players[frame.owner.index()].alive {
                    state.stack.pop();
                    return false;
                }
                if state.zones.draw_pile.is_empty() && !state.zones.discard_pile.is_empty() {
                    reshuffle_discard_into_draw_pile(state, sink);
                }
                let Some(&top_card) = state.zones.draw_pile.first() else {
                    sink.emit(GameEvent::DrawSkippedEmptyDeck {
                        seat: frame.owner,
                        requested: 1,
                        actual: 0,
                    });
                    state.stack.pop();
                    return false;
                };
                frame.card = Some(top_card);
                frame.stage = 1;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SkillAction(frame);
                }
                push_move_cards(
                    state,
                    &[(top_card, Zone::Hand(frame.owner), None)],
                    MoveReason::Draw,
                    Some(frame.owner),
                );
                false
            }
            1 => {
                if state.players[frame.owner.index()].alive
                    && let Some(card_id) = frame.card
                    && state.zones.zone_of(card_id) == Zone::Hand(frame.owner)
                    && card_def(card_id).kind.category() == CardCategory::Basic
                {
                    state.open_decision(frame.owner);
                    true
                } else {
                    state.stack.pop();
                    false
                }
            }
            _ => {
                state.stack.pop();
                false
            }
        },
        SkillId::Niepan => {
            let owner = frame.owner;
            if !state.players[owner.index()].alive {
                state.stack.pop();
                return false;
            }
            match frame.stage {
                0 => {
                    let mut batch =
                        FixedVec::<(CardId, Zone, Option<CardKind>), MOVE_BATCH_MAX_CARDS>::new();
                    for &c in state.zones.hand(owner) {
                        if !batch.try_push((c, Zone::DiscardPile, None)) {
                            break;
                        }
                    }
                    for slot in EquipSlot::ALL {
                        if batch.is_full() {
                            break;
                        }
                        if let Some(c) = state.zones.equip(owner, slot) {
                            let _ = batch.try_push((c, Zone::DiscardPile, None));
                        }
                    }
                    for jc in state.zones.judge_zone(owner) {
                        if !batch.try_push((jc.card_id, Zone::DiscardPile, None)) {
                            break;
                        }
                    }
                    if !batch.is_empty() {
                        push_move_cards(state, batch.as_slice(), MoveReason::Discard, Some(owner));
                    } else {
                        frame.stage = 1;
                        if let Some(slot) = state.stack.last_mut() {
                            slot.frame = Frame::SkillAction(frame);
                        }
                    }
                    false
                }
                1 => {
                    if state.players[owner.index()].chained {
                        state.players[owner.index()].chained = false;
                        sink.emit(GameEvent::PlayerChainedChanged {
                            seat: owner,
                            chained: false,
                        });
                    }
                    if state.players[owner.index()].turned_over {
                        state.players[owner.index()].turned_over = false;
                        sink.emit(GameEvent::PlayerTurnedOverChanged {
                            seat: owner,
                            turned_over: false,
                        });
                    }
                    frame.stage = 2;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SkillAction(frame);
                    }
                    push_draw_cards(state, owner, 3, sink);
                    false
                }
                2 => {
                    state.stack.pop();
                    let p = &mut state.players[owner.index()];
                    let target_hp = 3i8.min(p.max_hp);
                    if p.hp < target_hp {
                        let amount = (target_hp - p.hp) as u8;
                        p.hp = target_hp;
                        sink.emit(GameEvent::HpRecovered {
                            seat: owner,
                            amount,
                        });
                    }
                    false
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
    _state: &GameState,
    frame: &SkillActionFrame,
) -> Option<PromptKind> {
    match frame.skill_id {
        SkillId::Guanxing => Some(PromptKind::GuanxingArrange {
            cards: frame
                .pool
                .iter()
                .copied()
                .map(CardView::from_card_id)
                .collect(),
        }),
        SkillId::Jizhi if frame.stage == 1 => frame.card.map(|card_id| PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            selectable_cards: vec![card_id],
            reason: SelectCardsReason::JizhiDiscard,
            is_combinatorial: false,
        }),
        _ => None,
    }
}

pub(crate) fn skill_action_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    match frame.skill_id {
        SkillId::Guanxing => Some("GuanxingArrange"),
        SkillId::Jizhi if frame.stage == 1 => Some("SelectCards"),
        _ => None,
    }
}

pub(crate) fn validate_skill_action(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match frame.skill_id {
        SkillId::Guanxing => match action {
            Action::SubmitGuanxing { top, bottom } => {
                if top.len() + bottom.len() != frame.pool.len() {
                    return Err(ActionError::InvalidCardSelection(
                        "guanxing card count mismatch".into(),
                    ));
                }
                let mut seen = CardMask::EMPTY;
                for &c in top.iter().chain(bottom.iter()) {
                    if seen.contains(c) {
                        return Err(ActionError::DuplicateCard(c));
                    }
                    if !frame.pool.contains(&c) {
                        return Err(ActionError::InvalidCardSelection(format!(
                            "card {c:?} is not in guanxing pool"
                        )));
                    }
                    seen.insert(c);
                }
                Ok(())
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        SkillId::Jizhi if frame.stage == 1 => match action {
            Action::Pass => Ok(()),
            Action::ConfirmCards { cards } => {
                if cards.len() != 1 {
                    return Err(ActionError::CardCountOutOfRange {
                        min: 1,
                        max: 1,
                        actual: cards.len() as u8,
                    });
                }
                let card_id = cards[0];
                if frame.card != Some(card_id)
                    || state.zones.zone_of(card_id) != Zone::Hand(frame.owner)
                {
                    return Err(ActionError::InvalidCardSelection(format!(
                        "card {card_id:?} is not the Jizhi-drawn basic card"
                    )));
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
    sink: &mut S,
) {
    let Some(entry) = state.stack.pop() else {
        return;
    };
    let Frame::SkillAction(frame) = entry.frame else {
        return;
    };

    match frame.skill_id {
        SkillId::Guanxing => {
            if let Action::SubmitGuanxing { top, bottom } = action {
                for &c in frame.pool.iter() {
                    if state.zones.zone_of(c) == Zone::DrawPile {
                        state.zones.draw_pile.remove_first(&c);
                    }
                }
                for &c in top.iter().rev() {
                    if state.zones.zone_of(c) == Zone::DrawPile {
                        state.zones.draw_pile.insert(0, c);
                    }
                }
                for &c in &bottom {
                    if state.zones.zone_of(c) == Zone::DrawPile {
                        state.zones.draw_pile.push(c);
                    }
                }
            }
        }
        SkillId::Jizhi => {
            if let Action::ConfirmCards { cards } = action
                && let Some(&card_id) = cards.first()
                && state.zones.zone_of(card_id) == Zone::Hand(frame.owner)
            {
                let def = card_def(card_id);
                sink.emit(GameEvent::CardShown {
                    seat: frame.owner,
                    card_id,
                    suit: def.suit,
                    rank: def.rank,
                });
                let p = &mut state.players[frame.owner.index()];
                p.hand_limit_turn_delta = p.hand_limit_turn_delta.saturating_add(1);
                push_move_cards(
                    state,
                    &[(card_id, Zone::DiscardPile, None)],
                    MoveReason::Discard,
                    Some(frame.owner),
                );
            }
        }
        _ => {}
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

pub(crate) fn trick_ignores_distance(state: &GameState, user: Seat) -> bool {
    seat_has_active_skill(state, user, SkillId::Qicai)
}

pub(crate) fn is_card_target_immune(
    state: &GameState,
    _user: Seat,
    play: &CardPlay,
    target: Seat,
) -> bool {
    (play.kind.is_slash() || play.kind == CardKind::Duel)
        && state.zones.hand(target).is_empty()
        && seat_has_active_skill(state, target, SkillId::Kongcheng)
}

pub(crate) fn equip_protected_from_other_discard(
    state: &GameState,
    chooser: Seat,
    target: Seat,
    slot: EquipSlot,
) -> bool {
    chooser != target
        && matches!(
            slot,
            EquipSlot::Armor | EquipSlot::OffensiveHorse | EquipSlot::DefensiveHorse
        )
        && seat_has_active_skill(state, target, SkillId::Qicai)
}

pub(crate) fn virtual_armor(state: &GameState, seat: Seat, ignore_armor: bool) -> Option<CardKind> {
    if !ignore_armor
        && state.zones.equip(seat, EquipSlot::Armor).is_none()
        && seat_has_active_skill(state, seat, SkillId::Bazhen)
    {
        Some(CardKind::EightDiagram)
    } else {
        None
    }
}
