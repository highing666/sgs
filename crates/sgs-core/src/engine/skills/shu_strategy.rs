//! M2-4 Shu strategy 4 generals:
//! 标诸葛亮 (Guanxing, Kongcheng), 界黄月英 (Jizhi, Qicai),
//! 卧龙诸葛亮 (Bazhen, Huoji, Kanpo), 庞统 (Lianhuan, Niepan).

use crate::deck::card_def;
use crate::engine::movement::{push_draw_cards, push_move_cards, reshuffle_discard_into_draw_pile};
use crate::engine::skills::{mark_limited_skill_used, push_skill_action, seat_has_active_skill};
use crate::engine::{FrameReturn, tricks_multi, tricks_single};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, CardView, PromptKind, RespondKind, SelectCardsReason, SkillSource,
    UsableSkillHint,
};
use crate::queries::{alive_seats_in_order, is_valid_card_target};
use crate::skills::{SkillId, Timing};
use crate::state::{
    DyingFrame, Frame, GameState, MOVE_BATCH_MAX_CARDS, PhaseFrame, SkillActionFrame,
};
use crate::types::{
    CardCategory, CardColor, CardId, CardKind, CardMask, CardPlay, EquipSlot, FixedVec, MoveReason,
    Phase, Seat, Suit, Zone,
};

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

#[inline]
fn subject_dying_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&DyingFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    if entry.interrupted {
        return None;
    }
    match &entry.frame {
        Frame::Dying(f) => Some(f),
        _ => None,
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

pub(crate) fn collect_conversion_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    if state.players[seat.index()].hand_cards_banned_until_turn_end {
        return;
    }
    if seat_has_active_skill(state, seat, SkillId::Huoji)
        && state
            .zones
            .hand(seat)
            .iter()
            .any(|&c| card_def(c).suit.color() == CardColor::Red)
    {
        let dummy = CardPlay::from_virtual(CardKind::FireAttack, &[], Some(SkillId::Huoji));
        let has_target = alive_seats_in_order(state, seat)
            .iter()
            .copied()
            .any(|t| is_valid_card_target(state, seat, &dummy, t));
        if has_target {
            hints.push(UsableSkillHint {
                skill_id: SkillId::Huoji,
                source: SkillSource::General,
                equip_slot: None,
            });
        }
    }
    if seat_has_active_skill(state, seat, SkillId::Lianhuan)
        && state
            .zones
            .hand(seat)
            .iter()
            .any(|&c| card_def(c).suit == Suit::Club)
    {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Lianhuan,
            source: SkillSource::General,
            equip_slot: None,
        });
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
        SkillId::Huoji => Some(validate_huoji_use(
            state, actor, cards, targets, as_card, recast,
        )),
        SkillId::Lianhuan => Some(validate_lianhuan_use(
            state, actor, cards, targets, as_card, recast,
        )),
        SkillId::Kanpo => Some(Err(ActionError::InvalidSkillChoice(SkillId::Kanpo))),
        _ => None,
    }
}

fn validate_huoji_use(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    as_card: Option<CardKind>,
    recast: bool,
) -> Result<(), ActionError> {
    if !seat_has_active_skill(state, actor, SkillId::Huoji) {
        return Err(ActionError::InvalidSkillChoice(SkillId::Huoji));
    }
    if state.players[actor.index()].hand_cards_banned_until_turn_end {
        return Err(ActionError::InvalidCardSelection(
            "hand cards are banned until TurnEnd".into(),
        ));
    }
    if recast {
        return Err(ActionError::InvalidCardSelection(
            "Huoji cannot be recasted".into(),
        ));
    }
    if let Some(k) = as_card
        && k != CardKind::FireAttack
    {
        return Err(ActionError::InvalidCardSelection(format!(
            "Huoji only converts into FireAttack, got {k:?}"
        )));
    }
    if cards.len() != 1 {
        return Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: 1,
            actual: cards.len() as u8,
        });
    }
    let card_id = cards[0];
    if state.zones.zone_of(card_id) != Zone::Hand(actor)
        || card_def(card_id).suit.color() != CardColor::Red
    {
        return Err(ActionError::InvalidCardSelection(format!(
            "Huoji requires a red hand card, got {card_id:?}"
        )));
    }
    if targets.len() != 1 {
        return Err(ActionError::InvalidTargetSelection(format!(
            "FireAttack requires 1 target, got {}",
            targets.len()
        )));
    }
    let play = CardPlay::from_virtual(CardKind::FireAttack, cards, Some(SkillId::Huoji));
    if !is_valid_card_target(state, actor, &play, targets[0]) {
        return Err(ActionError::InvalidTargetSelection(format!(
            "{:?} is not a valid FireAttack target",
            targets[0]
        )));
    }
    Ok(())
}

fn validate_lianhuan_use(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    as_card: Option<CardKind>,
    recast: bool,
) -> Result<(), ActionError> {
    if !seat_has_active_skill(state, actor, SkillId::Lianhuan) {
        return Err(ActionError::InvalidSkillChoice(SkillId::Lianhuan));
    }
    if state.players[actor.index()].hand_cards_banned_until_turn_end {
        return Err(ActionError::InvalidCardSelection(
            "hand cards are banned until TurnEnd".into(),
        ));
    }
    if let Some(k) = as_card
        && k != CardKind::IronChain
    {
        return Err(ActionError::InvalidCardSelection(format!(
            "Lianhuan only converts into IronChain, got {k:?}"
        )));
    }
    if cards.len() != 1 {
        return Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: 1,
            actual: cards.len() as u8,
        });
    }
    let card_id = cards[0];
    if state.zones.zone_of(card_id) != Zone::Hand(actor) || card_def(card_id).suit != Suit::Club {
        return Err(ActionError::InvalidCardSelection(format!(
            "Lianhuan requires a club hand card, got {card_id:?}"
        )));
    }
    if recast {
        if !targets.is_empty() {
            return Err(ActionError::InvalidTargetSelection(
                "Lianhuan IronChain Recast takes no targets".into(),
            ));
        }
        return Ok(());
    }
    if targets.is_empty() || targets.len() > 2 {
        return Err(ActionError::InvalidTargetSelection(format!(
            "IronChain requires 1..=2 targets, got {}",
            targets.len()
        )));
    }
    let play = CardPlay::from_virtual(CardKind::IronChain, cards, Some(SkillId::Lianhuan));
    for (i, &t) in targets.iter().enumerate() {
        if targets[..i].contains(&t) {
            return Err(ActionError::InvalidTargetSelection(format!(
                "duplicate target {t:?} for IronChain"
            )));
        }
        if !is_valid_card_target(state, actor, &play, t) {
            return Err(ActionError::InvalidTargetSelection(format!(
                "{t:?} is not a valid IronChain target"
            )));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_conversion_use<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: Vec<CardId>,
    targets: Vec<Seat>,
    recast: bool,
    sink: &mut S,
) -> bool {
    match skill_id {
        SkillId::Huoji => {
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Huoji,
                timing: Timing::CardUsing,
            });
            let play = CardPlay::from_virtual(CardKind::FireAttack, &cards, Some(SkillId::Huoji));
            tricks_single::apply_play_phase_single_trick(state, actor, play, &targets, sink);
            true
        }
        SkillId::Lianhuan => {
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Lianhuan,
                timing: Timing::CardUsing,
            });
            if recast {
                tricks_multi::apply_iron_chain_recast(state, actor, cards[0], sink);
            } else {
                let play =
                    CardPlay::from_virtual(CardKind::IronChain, &cards, Some(SkillId::Lianhuan));
                tricks_multi::apply_play_phase_multi_trick(state, actor, play, &targets, sink);
            }
            true
        }
        _ => false,
    }
}

pub(crate) fn enumerate_conversion_play(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if state.players[seat.index()].hand_cards_banned_until_turn_end {
        return;
    }
    if seat_has_active_skill(state, seat, SkillId::Huoji) {
        let dummy = CardPlay::from_virtual(CardKind::FireAttack, &[], Some(SkillId::Huoji));
        let valid_targets: FixedVec<Seat, 8> = {
            let mut v = FixedVec::new();
            for &t in alive_seats_in_order(state, seat).iter() {
                if is_valid_card_target(state, seat, &dummy, t) {
                    v.push(t);
                }
            }
            v
        };
        if !valid_targets.is_empty() {
            let mut added = 0usize;
            'huoji: for &c in state.zones.hand(seat) {
                if card_def(c).suit.color() != CardColor::Red {
                    continue;
                }
                for &t in valid_targets.iter() {
                    out.push(Action::UseCard {
                        cards: vec![c],
                        targets: vec![t],
                        as_card: Some(CardKind::FireAttack),
                        recast: false,
                        skill_id: Some(SkillId::Huoji),
                    });
                    added += 1;
                    if added >= 16 {
                        break 'huoji;
                    }
                }
            }
        }
    }
    if seat_has_active_skill(state, seat, SkillId::Lianhuan) {
        let mut added = 0usize;
        let cap = 24usize;
        for &c in state.zones.hand(seat) {
            if card_def(c).suit != Suit::Club {
                continue;
            }
            if added < cap {
                out.push(Action::UseCard {
                    cards: vec![c],
                    targets: Vec::new(),
                    as_card: Some(CardKind::IronChain),
                    recast: true,
                    skill_id: Some(SkillId::Lianhuan),
                });
                added += 1;
            }
            let play = CardPlay::from_virtual(CardKind::IronChain, &[c], Some(SkillId::Lianhuan));
            let mut valid_targets = FixedVec::<Seat, 8>::new();
            for &t in alive_seats_in_order(state, seat).iter() {
                if is_valid_card_target(state, seat, &play, t) {
                    valid_targets.push(t);
                }
            }
            for &t in valid_targets.iter() {
                if added >= cap {
                    break;
                }
                out.push(Action::UseCard {
                    cards: vec![c],
                    targets: vec![t],
                    as_card: Some(CardKind::IronChain),
                    recast: false,
                    skill_id: Some(SkillId::Lianhuan),
                });
                added += 1;
            }
            let vt = valid_targets.as_slice();
            'pairs: for i in 0..vt.len() {
                for j in (i + 1)..vt.len() {
                    if added >= cap {
                        break 'pairs;
                    }
                    out.push(Action::UseCard {
                        cards: vec![c],
                        targets: vec![vt[i], vt[j]],
                        as_card: Some(CardKind::IronChain),
                        recast: false,
                        skill_id: Some(SkillId::Lianhuan),
                    });
                    added += 1;
                }
            }
            if added >= cap {
                break;
            }
        }
    }
}

pub(crate) fn validate_conversion_response(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    respond_kind: RespondKind,
    required_cards: &[CardKind],
    cards: &[CardId],
    as_card: Option<CardKind>,
) -> Option<Result<(), ActionError>> {
    if skill_id != SkillId::Kanpo {
        return None;
    }
    Some(validate_kanpo_response(
        state,
        seat,
        respond_kind,
        required_cards,
        cards,
        as_card,
    ))
}

fn validate_kanpo_response(
    state: &GameState,
    seat: Seat,
    respond_kind: RespondKind,
    required_cards: &[CardKind],
    cards: &[CardId],
    as_card: Option<CardKind>,
) -> Result<(), ActionError> {
    if respond_kind != RespondKind::Use
        || !required_cards.contains(&CardKind::Nullification)
        || !seat_has_active_skill(state, seat, SkillId::Kanpo)
    {
        return Err(ActionError::InvalidSkillChoice(SkillId::Kanpo));
    }
    if state.players[seat.index()].hand_cards_banned_until_turn_end {
        return Err(ActionError::InvalidCardSelection(
            "hand cards are banned until TurnEnd".into(),
        ));
    }
    if let Some(k) = as_card
        && k != CardKind::Nullification
    {
        return Err(ActionError::InvalidCardSelection(format!(
            "Kanpo only converts into Nullification, got {k:?}"
        )));
    }
    if cards.len() != 1 {
        return Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: 1,
            actual: cards.len() as u8,
        });
    }
    let card_id = cards[0];
    if state.zones.zone_of(card_id) != Zone::Hand(seat)
        || card_def(card_id).suit.color() != CardColor::Black
    {
        return Err(ActionError::InvalidCardSelection(format!(
            "Kanpo requires a black hand card, got {card_id:?}"
        )));
    }
    Ok(())
}

pub(crate) fn enumerate_conversion_response(
    state: &GameState,
    seat: Seat,
    respond_kind: RespondKind,
    required_cards: &[CardKind],
    out: &mut Vec<Action>,
) {
    if respond_kind != RespondKind::Use
        || !required_cards.contains(&CardKind::Nullification)
        || state.players[seat.index()].hand_cards_banned_until_turn_end
        || !seat_has_active_skill(state, seat, SkillId::Kanpo)
    {
        return;
    }
    let mut added = 0usize;
    for &c in state.zones.hand(seat) {
        if card_def(c).suit.color() != CardColor::Black {
            continue;
        }
        out.push(Action::SubmitResponse {
            cards: vec![c],
            as_card: Some(CardKind::Nullification),
            skill_id: Some(SkillId::Kanpo),
        });
        added += 1;
        if added >= 16 {
            break;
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
