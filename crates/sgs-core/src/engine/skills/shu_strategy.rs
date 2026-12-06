//! Shu strategy 4 generals (9 skills):
//! - 标诸葛亮 (`Guanxing`, `Kongcheng` [passive])
//! - 界黄月英 (`Jizhi`, `Qicai` [passive])
//! - 卧龙诸葛亮 (`Bazhen` [passive], `Huoji` [VIRTUAL_CONVERSIONS], `Kanpo` [VIRTUAL_CONVERSIONS])
//! - 庞统 (`Lianhuan` [VIRTUAL_CONVERSIONS], `Niepan`)

use crate::deck::card_def;
use crate::engine::movement::{push_draw_cards, push_move_cards, reshuffle_discard_into_draw_pile};
use crate::engine::skills::{
    mark_limited_skill_used, push_skill_action, replace_top_skill_action, subject_dying_frame,
    subject_frame, subject_phase_frame,
};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{Action, ActionError, CardView, PromptKind, SelectCardsReason};
use crate::skills::{SkillId, Timing};
use crate::state::{
    Frame, GameState, MOVE_BATCH_MAX_CARDS, ShuStrategySkillState, SkillActionFrame,
    SkillActionState,
};
use crate::types::{
    CardCategory, CardId, CardKind, CardMask, EquipSlot, FixedVec, MoveReason, Phase, Seat, Zone,
};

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
            guanxing_execute_trigger(state, seat, sink)
        }
        (SkillId::Jizhi, Timing::CardUsing) => {
            push_skill_action(
                state,
                SkillActionFrame::new(
                    seat,
                    SkillActionState::ShuStrategy(ShuStrategySkillState::JizhiDraw),
                ),
            );
        }
        (SkillId::Niepan, Timing::Dying) => {
            mark_limited_skill_used(state, seat, SkillId::Niepan);
            push_skill_action(
                state,
                SkillActionFrame::new(
                    seat,
                    SkillActionState::ShuStrategy(ShuStrategySkillState::NiepanDiscardAll),
                ),
            );
        }
        _ => {}
    }
}

pub(crate) fn step_skill_action<S: EventSink>(
    state: &mut GameState,
    owner: Seat,
    skill_state: ShuStrategySkillState,
    sink: &mut S,
) -> bool {
    match skill_state {
        ShuStrategySkillState::Guanxing { pool } => guanxing_step(state, owner, &pool),
        ShuStrategySkillState::JizhiDraw => jizhi_step_draw(state, owner, sink),
        ShuStrategySkillState::JizhiAwaitDiscard { card } => {
            jizhi_step_await_discard(state, owner, card)
        }
        ShuStrategySkillState::NiepanDiscardAll => niepan_step_discard_all(state, owner),
        ShuStrategySkillState::NiepanResetAndDraw => niepan_step_reset_and_draw(state, owner, sink),
        ShuStrategySkillState::NiepanHeal => niepan_step_heal(state, owner, sink),
    }
}

pub(crate) fn skill_action_prompt(skill_state: &ShuStrategySkillState) -> Option<PromptKind> {
    match skill_state {
        ShuStrategySkillState::Guanxing { pool } => guanxing_prompt(pool),
        ShuStrategySkillState::JizhiAwaitDiscard { card } => Some(jizhi_prompt(*card)),
        ShuStrategySkillState::JizhiDraw
        | ShuStrategySkillState::NiepanDiscardAll
        | ShuStrategySkillState::NiepanResetAndDraw
        | ShuStrategySkillState::NiepanHeal => None,
    }
}

pub(crate) fn skill_action_prompt_label(
    skill_state: &ShuStrategySkillState,
) -> Option<&'static str> {
    match skill_state {
        ShuStrategySkillState::Guanxing { .. } => Some("GuanxingArrange"),
        ShuStrategySkillState::JizhiAwaitDiscard { .. } => Some("SelectCards"),
        ShuStrategySkillState::JizhiDraw
        | ShuStrategySkillState::NiepanDiscardAll
        | ShuStrategySkillState::NiepanResetAndDraw
        | ShuStrategySkillState::NiepanHeal => None,
    }
}

pub(crate) fn validate_skill_action(
    state: &GameState,
    owner: Seat,
    skill_state: &ShuStrategySkillState,
    action: &Action,
) -> Result<(), ActionError> {
    match skill_state {
        ShuStrategySkillState::Guanxing { pool } => guanxing_validate(pool, action),
        ShuStrategySkillState::JizhiAwaitDiscard { card } => {
            jizhi_validate(state, owner, *card, action)
        }
        ShuStrategySkillState::JizhiDraw
        | ShuStrategySkillState::NiepanDiscardAll
        | ShuStrategySkillState::NiepanResetAndDraw
        | ShuStrategySkillState::NiepanHeal => Err(ActionError::NoActivePrompt),
    }
}

pub(crate) fn apply_skill_action<S: EventSink>(
    state: &mut GameState,
    owner: Seat,
    skill_state: ShuStrategySkillState,
    action: Action,
    sink: &mut S,
) {
    state.stack.pop();
    match skill_state {
        ShuStrategySkillState::Guanxing { pool } => guanxing_apply(state, &pool, action),
        ShuStrategySkillState::JizhiAwaitDiscard { .. } => jizhi_apply(state, owner, action, sink),
        ShuStrategySkillState::JizhiDraw
        | ShuStrategySkillState::NiepanDiscardAll
        | ShuStrategySkillState::NiepanResetAndDraw
        | ShuStrategySkillState::NiepanHeal => {}
    }
}

// =============================================================================
// 标诸葛亮: 【观星】(`Guanxing`)
// =============================================================================

fn guanxing_execute_trigger<S: EventSink>(state: &mut GameState, seat: Seat, sink: &mut S) {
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
        SkillActionFrame::new(
            seat,
            SkillActionState::ShuStrategy(ShuStrategySkillState::Guanxing { pool }),
        ),
    );
}

fn guanxing_step(state: &mut GameState, owner: Seat, pool: &FixedVec<CardId, 8>) -> bool {
    if !state.players[owner.index()].alive || pool.is_empty() {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn guanxing_prompt(pool: &FixedVec<CardId, 8>) -> Option<PromptKind> {
    Some(PromptKind::GuanxingArrange {
        cards: pool.iter().copied().map(CardView::from_card_id).collect(),
    })
}

fn guanxing_validate(pool: &FixedVec<CardId, 8>, action: &Action) -> Result<(), ActionError> {
    match action {
        Action::SubmitGuanxing { top, bottom } => {
            if top.len() + bottom.len() != pool.len() {
                return Err(ActionError::InvalidCardSelection(
                    "guanxing card count mismatch".into(),
                ));
            }
            let mut seen = CardMask::EMPTY;
            for &c in top.iter().chain(bottom.iter()) {
                if seen.contains(c) {
                    return Err(ActionError::DuplicateCard(c));
                }
                if !pool.contains(&c) {
                    return Err(ActionError::InvalidCardSelection(format!(
                        "card {c:?} is not in guanxing pool"
                    )));
                }
                seen.insert(c);
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn guanxing_apply(state: &mut GameState, pool: &FixedVec<CardId, 8>, action: Action) {
    if let Action::SubmitGuanxing { top, bottom } = action {
        for &c in pool.iter() {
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

// =============================================================================
// 界黄月英: 【集智】(`Jizhi`)
// =============================================================================

#[inline]
fn is_normal_trick_use_by(state: &GameState, subject_frame_idx: Option<u8>, seat: Seat) -> bool {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::SingleTrick(f)) => {
            f.user == seat && f.card_play.kind.category() == CardCategory::Trick
        }
        Some(Frame::MultiTrick(f)) => {
            f.user == seat && f.card_play.kind.category() == CardCategory::Trick
        }
        Some(Frame::Nullify(f)) => f.last_user == Some(seat),
        _ => false,
    }
}

fn jizhi_step_draw<S: EventSink>(state: &mut GameState, owner: Seat, sink: &mut S) -> bool {
    if !state.players[owner.index()].alive {
        state.stack.pop();
        return false;
    }
    if state.zones.draw_pile.is_empty() && !state.zones.discard_pile.is_empty() {
        reshuffle_discard_into_draw_pile(state, sink);
    }
    let Some(&top_card) = state.zones.draw_pile.first() else {
        sink.emit(GameEvent::DrawSkippedEmptyDeck {
            seat: owner,
            requested: 1,
            actual: 0,
        });
        state.stack.pop();
        return false;
    };
    replace_top_skill_action(
        state,
        SkillActionFrame::new(
            owner,
            SkillActionState::ShuStrategy(ShuStrategySkillState::JizhiAwaitDiscard {
                card: top_card,
            }),
        ),
    );
    push_move_cards(
        state,
        &[(top_card, Zone::Hand(owner), None)],
        MoveReason::Draw,
        Some(owner),
    );
    false
}

fn jizhi_step_await_discard(state: &mut GameState, owner: Seat, card_id: CardId) -> bool {
    if state.players[owner.index()].alive
        && state.zones.zone_of(card_id) == Zone::Hand(owner)
        && card_def(card_id).kind.category() == CardCategory::Basic
    {
        state.open_decision(owner);
        true
    } else {
        state.stack.pop();
        false
    }
}

fn jizhi_prompt(card_id: CardId) -> PromptKind {
    PromptKind::SelectCards {
        min_count: 1,
        max_count: 1,
        allow_pass: true,
        selectable_cards: vec![card_id],
        reason: SelectCardsReason::JizhiDiscard,
        is_combinatorial: false,
    }
}

fn jizhi_validate(
    state: &GameState,
    owner: Seat,
    drawn_card: CardId,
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
            let card_id = cards[0];
            if drawn_card != card_id || state.zones.zone_of(card_id) != Zone::Hand(owner) {
                return Err(ActionError::InvalidCardSelection(format!(
                    "card {card_id:?} is not the Jizhi-drawn basic card"
                )));
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn jizhi_apply<S: EventSink>(state: &mut GameState, owner: Seat, action: Action, sink: &mut S) {
    if let Action::ConfirmCards { cards } = action
        && let Some(&card_id) = cards.first()
        && state.zones.zone_of(card_id) == Zone::Hand(owner)
    {
        let def = card_def(card_id);
        sink.emit(GameEvent::CardShown {
            seat: owner,
            card_id,
            suit: def.suit,
            rank: def.rank,
        });
        let p = &mut state.players[owner.index()];
        p.hand_limit_turn_delta = p.hand_limit_turn_delta.saturating_add(1);
        push_move_cards(
            state,
            &[(card_id, Zone::DiscardPile, None)],
            MoveReason::Discard,
            Some(owner),
        );
    }
}

// =============================================================================
// 庞统: 【涅槃】(`Niepan`)
// =============================================================================

fn niepan_step_discard_all(state: &mut GameState, owner: Seat) -> bool {
    if !state.players[owner.index()].alive {
        state.stack.pop();
        return false;
    }
    let mut batch = FixedVec::<(CardId, Zone, Option<CardKind>), MOVE_BATCH_MAX_CARDS>::new();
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
        replace_top_skill_action(
            state,
            SkillActionFrame::new(
                owner,
                SkillActionState::ShuStrategy(ShuStrategySkillState::NiepanResetAndDraw),
            ),
        );
    }
    false
}

fn niepan_step_reset_and_draw<S: EventSink>(
    state: &mut GameState,
    owner: Seat,
    sink: &mut S,
) -> bool {
    if !state.players[owner.index()].alive {
        state.stack.pop();
        return false;
    }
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
    replace_top_skill_action(
        state,
        SkillActionFrame::new(
            owner,
            SkillActionState::ShuStrategy(ShuStrategySkillState::NiepanHeal),
        ),
    );
    push_draw_cards(state, owner, 3, sink);
    false
}

fn niepan_step_heal<S: EventSink>(state: &mut GameState, owner: Seat, sink: &mut S) -> bool {
    state.stack.pop();
    if !state.players[owner.index()].alive {
        return false;
    }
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
