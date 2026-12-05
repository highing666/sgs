//! Basic card resolution, Damage vs LoseHp pipeline, Dying sequential Peach/Alcohol,
//! Death sequence & win-condition priority (M1-2 / #21).

use crate::deck::card_def;
use crate::engine::equip;
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::request_card::{CardRequest, push_request_card};
use crate::engine::{push_trigger_window, push_trigger_window_for};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{DyingContext, PromptKind, RespondKind};
use crate::queries::alive_seats_in_order;
use crate::skills::{SkillId, Timing};
use crate::state::{
    BasicEffectFrame, BasicEffectKind, DamageFrame, DamageStage, DeathFrame, DeathStage,
    DyingFrame, DyingStage, Frame, GameState, LoseHpFrame, LoseHpStage, MOVE_BATCH_MAX_CARDS,
    RequestCardKind, SlashFrame, SlashStage, StackEntry, TurnStage,
};
use crate::types::{
    CardId, CardKind, CardPlay, DamageElement, EquipSlot, FixedVec, MatchResult, MatchStatus,
    MoveReason, Role, SEAT_COUNT, Seat, Zone,
};

/// Apply a validated Play-phase `Peach` or `Alcohol` `CardPlay` targeting `actor`.
pub(crate) fn apply_play_phase_basic_self_card<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    play: CardPlay,
    sink: &mut S,
) {
    let virtual_as = play.source_skill.map(|_| play.kind);
    let from_hand = !play.cards.is_empty()
        && play
            .cards
            .iter()
            .any(|&c| state.zones.zone_of(c) == Zone::Hand(actor));
    match play.kind {
        CardKind::Peach => {
            sink.emit_with(|| GameEvent::CardUsed {
                seat: actor,
                kind: CardKind::Peach,
                cards: play.cards.as_slice().to_vec(),
                targets: vec![actor],
            });
            let heal_amount =
                1u8.saturating_add(crate::engine::skills::peach_heal_bonus(state, actor, actor));
            state
                .stack
                .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                    actor,
                    target: actor,
                    kind: BasicEffectKind::Heal {
                        amount: heal_amount,
                    },
                    cards: play.cards,
                    card_play: play,
                    from_hand,
                })));
            let effect_idx = state.stack.len().checked_sub(1).map(|i| i as u8);
            push_trigger_window_for(
                state,
                Timing::CardUsing,
                state.active_turn_seat,
                None,
                effect_idx,
            );
            let mut moves: FixedVec<(CardId, Zone, Option<CardKind>), 4> = FixedVec::new();
            for &c in play.cards.iter() {
                moves.push((c, Zone::ProcessingZone, virtual_as));
            }
            if !moves.is_empty() {
                push_move_cards(state, moves.as_slice(), MoveReason::Use, Some(actor));
            }
        }
        CardKind::Alcohol => {
            state.players[actor.index()].alcohol_used_in_play = state.players[actor.index()]
                .alcohol_used_in_play
                .saturating_add(1);
            sink.emit_with(|| GameEvent::CardUsed {
                seat: actor,
                kind: CardKind::Alcohol,
                cards: play.cards.as_slice().to_vec(),
                targets: vec![actor],
            });
            state
                .stack
                .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                    actor,
                    target: actor,
                    kind: BasicEffectKind::DrinkDrunk,
                    cards: play.cards,
                    card_play: play,
                    from_hand,
                })));
            let effect_idx = state.stack.len().checked_sub(1).map(|i| i as u8);
            push_trigger_window_for(
                state,
                Timing::CardUsing,
                state.active_turn_seat,
                None,
                effect_idx,
            );
            let mut moves: FixedVec<(CardId, Zone, Option<CardKind>), 4> = FixedVec::new();
            for &c in play.cards.iter() {
                moves.push((c, Zone::ProcessingZone, virtual_as));
            }
            if !moves.is_empty() {
                push_move_cards(state, moves.as_slice(), MoveReason::Use, Some(actor));
            }
        }
        _ => {}
    }
}

/// Push a `SlashFrame` onto the continuation stack (reused by PlayPhase, Collateral, Blade, etc.).
#[allow(clippy::too_many_arguments)]
pub fn push_slash<S: EventSink>(
    state: &mut GameState,
    user: Seat,
    card_play: CardPlay,
    targets: &[Seat],
    is_followup: bool,
    ignore_armor: bool,
    jink_required: u8,
    sink: &mut S,
) {
    // Consume drunk bonus on Slash Use (Blade follow-up never inherits prior Alcohol).
    let drunk_bonus = if !is_followup && state.players[user.index()].drunk {
        state.players[user.index()].drunk = false;
        true
    } else {
        false
    };

    // Order targets deterministically in Seat Order starting from active_turn_seat.
    let mut ordered = FixedVec::<Seat, 8>::new();
    for seat in alive_seats_in_order(state, state.active_turn_seat).iter() {
        if targets.contains(seat) {
            ordered.push(*seat);
        }
    }

    sink.emit_with(|| GameEvent::CardUsed {
        seat: user,
        kind: card_play.kind,
        cards: card_play.cards.as_slice().to_vec(),
        targets: ordered.as_slice().to_vec(),
    });

    let effective_jink_req = jink_required
        .max(crate::engine::skills::slash_jink_required(state, user))
        .max(1);
    state.stack.push(StackEntry::new(Frame::Slash(SlashFrame {
        user,
        targets: ordered,
        target_idx: 0,
        card_play,
        stage: SlashStage::MoveToProcessing,
        drunk_bonus,
        ignore_armor,
        is_followup,
        jink_required: effective_jink_req,
        jinks_used: 0,
        dodged: false,
        cancel_current_target: false,
        offset_checked: false,
        cannot_jink: false,
        target_transferred: false,
    })));

    let is_virtual = card_play.source_skill.is_some();
    let mut moves: FixedVec<(CardId, Zone, Option<CardKind>), 4> = FixedVec::new();
    for &c in card_play.cards.iter() {
        if state.zones.zone_of(c) != Zone::ProcessingZone {
            let virtual_as = if is_virtual || card_def(c).kind != card_play.kind {
                Some(card_play.kind)
            } else {
                None
            };
            moves.push((c, Zone::ProcessingZone, virtual_as));
        }
    }
    if !moves.is_empty() {
        push_move_cards(state, moves.as_slice(), MoveReason::Use, Some(user));
    }
}

/// Push a `DamageFrame` onto the continuation stack (runs full Damage modification & hurt pipeline).
pub fn push_damage(
    state: &mut GameState,
    source: Option<Seat>,
    target: Seat,
    amount: u8,
    element: DamageElement,
    ignore_armor: bool,
    from_card: Option<CardPlay>,
) {
    if amount == 0 || !state.players[target.index()].alive {
        return;
    }
    state.stack.push(StackEntry::new(Frame::Damage(DamageFrame {
        source,
        target,
        amount,
        element,
        stage: DamageStage::BeforeDamage,
        prevented: false,
        ignore_armor,
        is_chained_propagation: false,
        was_chained_origin: false,
        from_card,
    })));
}

/// Push a chain-propagated elemental `DamageFrame` (`is_chained_propagation = true`,
/// `ignore_armor = false`, so each propagated target runs its own independent armor/damage modifiers).
pub(crate) fn push_propagated_damage(
    state: &mut GameState,
    source: Option<Seat>,
    target: Seat,
    amount: u8,
    element: DamageElement,
    from_card: Option<CardPlay>,
) {
    if amount == 0 || !state.players[target.index()].alive {
        return;
    }
    state.stack.push(StackEntry::new(Frame::Damage(DamageFrame {
        source,
        target,
        amount,
        element,
        stage: DamageStage::BeforeDamage,
        prevented: false,
        ignore_armor: false,
        is_chained_propagation: true,
        was_chained_origin: false,
        from_card,
    })));
}

/// Push a `LoseHpFrame` onto the continuation stack (strictly bypasses all Damage modifiers,
/// prevention, hurt triggers, and elemental chain conduction; runs Dying before `AfterLoseHp`).
#[allow(dead_code)]
pub fn push_lose_hp(state: &mut GameState, target: Seat, amount: u8) {
    if amount == 0 || !state.players[target.index()].alive {
        return;
    }
    state.stack.push(StackEntry::new(Frame::LoseHp(LoseHpFrame {
        target,
        amount,
        stage: LoseHpStage::Apply,
    })));
}

/// Advance the top `LoseHpFrame`:
/// `Apply` (deduct HP + Dying if hp <= 0) -> `AfterLoseHp` (fire `Timing::AfterLoseHp` if alive) -> `Done`.
pub(crate) fn step_lose_hp<S: EventSink>(state: &mut GameState, sink: &mut S) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::LoseHp(mut frame) = top.frame else {
        return;
    };

    match frame.stage {
        LoseHpStage::Apply => {
            if frame.amount == 0 || !state.players[frame.target.index()].alive {
                state.stack.pop();
                return;
            }
            state.players[frame.target.index()].hp -= frame.amount as i8;
            sink.emit(GameEvent::HpLost {
                seat: frame.target,
                amount: frame.amount,
            });
            frame.stage = LoseHpStage::AfterLoseHp;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::LoseHp(frame);
            }
            if state.players[frame.target.index()].hp <= 0 {
                push_dying(state, frame.target, None);
            }
        }
        LoseHpStage::AfterLoseHp => {
            if !state.players[frame.target.index()].alive {
                state.stack.pop();
                return;
            }
            frame.stage = LoseHpStage::Done;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::LoseHp(frame);
            }
            push_trigger_window(state, Timing::AfterLoseHp, state.active_turn_seat, None);
        }
        LoseHpStage::Done => {
            state.stack.pop();
        }
    }
}

/// Push a `DyingFrame` onto the continuation stack (sequential Seat Order rescue starting from active turn seat).
pub fn push_dying(state: &mut GameState, dying_seat: Seat, damage_source: Option<Seat>) {
    if !state.players[dying_seat.index()].alive || state.players[dying_seat.index()].hp > 0 {
        return;
    }
    state.stack.push(StackEntry::new(Frame::Dying(DyingFrame {
        dying_seat,
        damage_source,
        origin_seat: state.active_turn_seat,
        seat_offset: 0,
        stage: DyingStage::Enter,
    })));
}

/// Advance the top `DyingFrame`. Returns `true` if awaiting a Peach / self-Alcohol `RespondCard` decision.
pub(crate) fn step_dying<S: EventSink>(state: &mut GameState, _sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::Dying(mut frame) = top.frame else {
        return false;
    };

    let dying_seat = frame.dying_seat;
    if !state.players[dying_seat.index()].alive || state.players[dying_seat.index()].hp > 0 {
        state.stack.pop();
        return false;
    }

    match frame.stage {
        DyingStage::Enter => {
            frame.stage = DyingStage::AskNext;
            frame.seat_offset = 0;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Dying(frame);
            }
            push_trigger_window(state, Timing::Dying, state.active_turn_seat, None);
            false
        }
        DyingStage::AskNext => {
            while frame.seat_offset < SEAT_COUNT {
                let asking_seat = Seat((frame.origin_seat.0 + frame.seat_offset) % SEAT_COUNT);
                if !state.players[asking_seat.index()].alive
                    || !crate::engine::skills::can_use_peach_in_dying(
                        state,
                        asking_seat,
                        dying_seat,
                    )
                {
                    frame.seat_offset += 1;
                    continue;
                }
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Dying(frame);
                }
                state.open_decision(asking_seat);
                return true;
            }

            // Exhausted all alive seats and target still has hp <= 0 -> transition to Death!
            let killer = frame.damage_source;
            state.stack.pop();
            push_death(state, dying_seat, killer);
            false
        }
    }
}

/// Build the `PromptKind::RespondCard` owned by the awaiting `DyingFrame`.
pub(crate) fn dying_prompt(state: &GameState, frame: &DyingFrame, asking_seat: Seat) -> PromptKind {
    let allow_alcohol = asking_seat == frame.dying_seat;
    let peaches_needed = (1 - state.players[frame.dying_seat.index()].hp).max(0) as u8;
    let required_cards = if allow_alcohol {
        vec![CardKind::Peach, CardKind::Alcohol]
    } else {
        vec![CardKind::Peach]
    };
    PromptKind::RespondCard {
        respond_kind: RespondKind::Use,
        required_cards,
        min_count: 1,
        max_count: 1,
        allow_pass: true,
        nullify_ctx: None,
        dying_ctx: Some(DyingContext {
            dying_seat: frame.dying_seat,
            peaches_needed,
            allow_alcohol,
        }),
        source_seat: frame.damage_source,
        target_seat: Some(frame.dying_seat),
    }
}

/// Push a `DeathFrame` onto the continuation stack.
pub fn push_death(state: &mut GameState, dead_seat: Seat, killer: Option<Seat>) {
    state.stack.push(StackEntry::new(Frame::Death(DeathFrame {
        dead_seat,
        killer,
        stage: DeathStage::RevealAndCheckWin,
    })));
}

/// Evaluate OL Classic 8-player Identity win priority:
/// 1. Lord dead & sole surviving seat is Renegade -> `RenegadeWin`
/// 2. Lord dead (all other cases) -> `RebelWin`
/// 3. All Rebels & Renegade dead & Lord alive -> `LordLoyalistWin`
pub fn check_win_condition(state: &GameState) -> Option<MatchResult> {
    let lord_alive = state
        .players
        .iter()
        .any(|p| p.alive && p.role == Role::Lord);
    if !lord_alive {
        let alive_count = state.players.iter().filter(|p| p.alive).count();
        let sole_renegade = alive_count == 1
            && state
                .players
                .iter()
                .any(|p| p.alive && p.role == Role::Renegade);
        if sole_renegade {
            return Some(MatchResult::RenegadeWin);
        }
        return Some(MatchResult::RebelWin);
    }

    let any_anti_lord_alive = state
        .players
        .iter()
        .any(|p| p.alive && matches!(p.role, Role::Rebel | Role::Renegade));
    if !any_anti_lord_alive {
        return Some(MatchResult::LordLoyalistWin);
    }

    None
}

fn damage_has_pending_chain_propagation(df: &DamageFrame) -> bool {
    df.was_chained_origin
        && !df.is_chained_propagation
        && !df.prevented
        && df.amount > 0
        && matches!(df.element, DamageElement::Fire | DamageElement::Thunder)
}

/// Mark every frame strictly above `TurnFrame(dead_turn_seat)` as `interrupted = true` for
/// panic-free LIFO `Cleanup`, and transition `TurnFrame(dead_turn_seat)` directly to `TurnStage::End`
/// so the turn terminates cleanly and advances to the next alive seat.
///
/// Exception (spec 01 §3.2): elemental `IronChain` conduction continues even if the active turn
/// seat dies as the origin or mid-chain, so an in-flight `DamageFrame` with pending conduction or
/// an active `ChainPropagateFrame` remains un-interrupted until propagation finishes (unless the
/// match is already `Finished`).
pub(crate) fn interrupt_current_turn(state: &mut GameState, dead_turn_seat: Seat) {
    state.clear_decision();
    state.pending_blind_map.clear();
    let keep_chain = state.status != MatchStatus::Finished;
    for entry in state.stack.iter_mut().rev() {
        if let Frame::Turn(tf) = &mut entry.frame
            && tf.seat == dead_turn_seat
        {
            tf.stage = TurnStage::End;
            break;
        }
        if keep_chain {
            match &entry.frame {
                Frame::ChainPropagate(_) => continue,
                Frame::Damage(df) if damage_has_pending_chain_propagation(df) => continue,
                _ => {}
            }
        }
        entry.interrupted = true;
    }
}

/// Advance the top `DeathFrame` through:
/// Reveal role & check win priority -> BeforeDeath hook -> Discard all dead seat cards ->
/// AfterDeath hook -> Kill Rebel (+3) / Lord kills Loyalist (discard Hand+Equip, keep Judge) ->
/// Finalize (cascade LIFO turn interrupt if active turn seat died).
pub(crate) fn step_death<S: EventSink>(state: &mut GameState, sink: &mut S) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::Death(mut frame) = top.frame else {
        return;
    };

    let dead_seat = frame.dead_seat;
    let killer = frame.killer;

    match frame.stage {
        DeathStage::RevealAndCheckWin => {
            let p = &mut state.players[dead_seat.index()];
            p.alive = false;
            p.role_revealed = true;
            p.chained = false;
            p.turned_over = false;
            p.drunk = false;
            sink.emit(GameEvent::PlayerDied {
                seat: dead_seat,
                killer,
            });

            // Strict win check BEFORE any death hooks, discards, or rewards/penalties!
            if let Some(result) = check_win_condition(state) {
                state.status = MatchStatus::Finished;
                state.result = Some(result);
                state.active_phase = None;
                state.clear_decision();
                state.pending_blind_map.clear();
                sink.emit(GameEvent::MatchFinished { result });
                for entry in state.stack.iter_mut() {
                    entry.interrupted = true;
                }
                return;
            }

            frame.stage = DeathStage::BeforeDeathHook;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Death(frame);
            }
        }
        DeathStage::BeforeDeathHook => {
            frame.stage = DeathStage::DiscardDeadCards;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Death(frame);
            }
            push_trigger_window(state, Timing::BeforeDeath, state.active_turn_seat, None);
        }
        DeathStage::DiscardDeadCards => {
            // Collect up to MOVE_BATCH_MAX_CARDS cards across Hand, EquipmentZone, JudgeZone, and SpecialPile.
            // Stay in DiscardDeadCards if more remain so even >32 cards drain safely with 1 batch at a time.
            let mut batch: Vec<(CardId, Zone, Option<CardKind>)> = Vec::new();
            for &c in state.zones.hand(dead_seat) {
                if batch.len() >= MOVE_BATCH_MAX_CARDS {
                    break;
                }
                batch.push((c, Zone::DiscardPile, None));
            }
            for slot in EquipSlot::ALL {
                if batch.len() >= MOVE_BATCH_MAX_CARDS {
                    break;
                }
                if let Some(c) = state.zones.equip(dead_seat, slot) {
                    batch.push((c, Zone::DiscardPile, None));
                }
            }
            for jc in state.zones.judge_zone(dead_seat) {
                if batch.len() >= MOVE_BATCH_MAX_CARDS {
                    break;
                }
                batch.push((jc.card_id, Zone::DiscardPile, None));
            }
            for &c in state.zones.special_pile_cards.iter() {
                if batch.len() >= MOVE_BATCH_MAX_CARDS {
                    break;
                }
                if matches!(state.zones.zone_of(c), Zone::SpecialPile(owner, _) if owner == dead_seat)
                {
                    batch.push((c, Zone::DiscardPile, None));
                }
            }

            if batch.is_empty() {
                frame.stage = DeathStage::AfterDeathHook;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Death(frame);
                }
            } else {
                push_move_cards(state, &batch, MoveReason::DeathDiscard, None);
            }
        }
        DeathStage::AfterDeathHook => {
            frame.stage = DeathStage::RewardsAndPenalties;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Death(frame);
            }
            push_trigger_window(state, Timing::Death, state.active_turn_seat, None);
        }
        DeathStage::RewardsAndPenalties => {
            let dead_role = state.players[dead_seat.index()].role;
            match dead_role {
                Role::Rebel => {
                    frame.stage = DeathStage::Finalize;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::Death(frame);
                    }
                    // Alive killer (including Rebel friendly-fire) draws 3; sourceless or dead killer draws 0.
                    if let Some(killer_seat) = killer
                        && state.players[killer_seat.index()].alive
                    {
                        push_draw_cards(state, killer_seat, 3, sink);
                    }
                }
                Role::Loyalist => {
                    if let Some(killer_seat) = killer
                        && state.players[killer_seat.index()].alive
                        && state.players[killer_seat.index()].role == Role::Lord
                    {
                        frame.stage = DeathStage::LordPenaltyDiscard;
                        if let Some(slot) = state.stack.last_mut() {
                            slot.frame = Frame::Death(frame);
                        }
                    } else {
                        frame.stage = DeathStage::Finalize;
                        if let Some(slot) = state.stack.last_mut() {
                            slot.frame = Frame::Death(frame);
                        }
                    }
                }
                Role::Lord | Role::Renegade => {
                    frame.stage = DeathStage::Finalize;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::Death(frame);
                    }
                }
            }
        }
        DeathStage::LordPenaltyDiscard => {
            // Lord killed Loyalist: discard all Hand & EquipmentZone cards, preserving JudgeZone!
            let Some(lord_seat) = killer else {
                frame.stage = DeathStage::Finalize;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Death(frame);
                }
                return;
            };
            let mut batch: Vec<(CardId, Zone, Option<CardKind>)> = Vec::new();
            for &c in state.zones.hand(lord_seat) {
                if batch.len() >= MOVE_BATCH_MAX_CARDS {
                    break;
                }
                batch.push((c, Zone::DiscardPile, None));
            }
            for slot in EquipSlot::ALL {
                if batch.len() >= MOVE_BATCH_MAX_CARDS {
                    break;
                }
                if let Some(c) = state.zones.equip(lord_seat, slot) {
                    batch.push((c, Zone::DiscardPile, None));
                }
            }
            if batch.is_empty() {
                frame.stage = DeathStage::Finalize;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Death(frame);
                }
            } else {
                push_move_cards(state, &batch, MoveReason::Discard, Some(lord_seat));
            }
        }
        DeathStage::Finalize => {
            state.stack.pop();
            if dead_seat == state.active_turn_seat {
                interrupt_current_turn(state, dead_seat);
            }
        }
    }
}

/// Apply `Action::Pass` or `Action::SubmitResponse` (Peach / self-Alcohol / Jijiu) to the awaiting `DyingFrame`.
pub(crate) fn apply_dying_response<S: EventSink>(
    state: &mut GameState,
    asking_seat: Seat,
    cards: Option<Vec<CardId>>,
    skill_id: Option<SkillId>,
    sink: &mut S,
) {
    let Some(top) = state.stack.last_mut() else {
        return;
    };
    let Frame::Dying(frame) = &mut top.frame else {
        return;
    };
    let dying_seat = frame.dying_seat;

    match cards {
        None => {
            // Seat gave up -> advance to next seat in Seat Order
            frame.seat_offset = frame.seat_offset.saturating_add(1);
        }
        Some(rescue_cards) => {
            // Single-seat consecutive rescue: do NOT increment `seat_offset`!
            // If `dying_seat` still has hp <= 0 after healing, `step_dying` re-prompts this same seat.
            // Dying self-Alcohol heals 1 HP without setting `drunk` and without consuming `alcohol_used_in_play`.
            let from_hand = rescue_cards
                .iter()
                .any(|&c| state.zones.zone_of(c) == Zone::Hand(asking_seat));
            let (play, virtual_as) = if let Some(sid) = skill_id {
                sink.emit(GameEvent::SkillTriggered {
                    seat: asking_seat,
                    skill_id: sid,
                    timing: Timing::CardUsing,
                });
                (
                    CardPlay::from_virtual(CardKind::Peach, &rescue_cards, Some(sid)),
                    Some(CardKind::Peach),
                )
            } else {
                (CardPlay::from_physical(rescue_cards[0]), None)
            };
            let kind = play.kind;
            sink.emit_with(|| GameEvent::CardUsed {
                seat: asking_seat,
                kind,
                cards: rescue_cards.clone(),
                targets: vec![dying_seat],
            });
            let heal_amount = if kind == CardKind::Peach {
                1u8.saturating_add(crate::engine::skills::peach_heal_bonus(
                    state,
                    asking_seat,
                    dying_seat,
                ))
            } else {
                1
            };
            let mut f_cards = FixedVec::new();
            for &c in &rescue_cards {
                f_cards.push(c);
            }
            state
                .stack
                .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                    actor: asking_seat,
                    target: dying_seat,
                    kind: BasicEffectKind::Heal {
                        amount: heal_amount,
                    },
                    cards: f_cards,
                    card_play: play,
                    from_hand,
                })));
            let effect_idx = state.stack.len().checked_sub(1).map(|i| i as u8);
            push_trigger_window_for(
                state,
                Timing::CardUsing,
                state.active_turn_seat,
                None,
                effect_idx,
            );
            let mut moves: FixedVec<(CardId, Zone, Option<CardKind>), 4> = FixedVec::new();
            for c in rescue_cards {
                moves.push((c, Zone::ProcessingZone, virtual_as));
            }
            push_move_cards(state, moves.as_slice(), MoveReason::Use, Some(asking_seat));
        }
    }
}

/// Apply a `RequestCard` (`Jink`) return directly to the owning `SlashFrame`.
pub(crate) fn on_slash_card_response(slash: &mut SlashFrame, response: Option<CardPlay>) {
    match response {
        None => {
            slash.dodged = false;
            slash.stage = SlashStage::AfterJink;
        }
        Some(_) => {
            slash.jinks_used = slash.jinks_used.saturating_add(1);
            if slash.jinks_used >= slash.jink_required {
                slash.dodged = true;
                slash.stage = SlashStage::AfterJink;
            }
        }
    }
}

/// Apply an `Axe` force-hit return directly to the owning `SlashFrame`.
pub(crate) fn on_slash_axe_forced_hit(slash: &mut SlashFrame) {
    slash.dodged = false;
}

/// Advance the top `SlashFrame`.
pub(crate) fn step_slash<S: EventSink>(state: &mut GameState, sink: &mut S) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::Slash(mut frame) = top.frame else {
        return;
    };

    match frame.stage {
        SlashStage::MoveToProcessing => {
            frame.stage = SlashStage::TargetSpecified;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Slash(frame);
            }
            push_trigger_window(state, Timing::CardUsing, state.active_turn_seat, None);
        }
        SlashStage::TargetSpecified => {
            if usize::from(frame.target_idx) >= frame.targets.len() {
                frame.stage = SlashStage::Cleanup;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return;
            }
            let target = frame.targets.as_slice()[usize::from(frame.target_idx)];
            if !state.players[target.index()].alive {
                frame.target_idx += 1;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return;
            }
            frame.jinks_used = 0;
            frame.dodged = false;
            frame.cancel_current_target = false;
            frame.offset_checked = false;
            frame.cannot_jink = crate::engine::skills::is_slash_undodgeable(
                state,
                frame.user,
                target,
                &frame.card_play,
            );
            frame.target_transferred = false;
            frame.stage = SlashStage::TargetConfirmed;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Slash(frame);
            }
            push_trigger_window(state, Timing::TargetSpecified, state.active_turn_seat, None);
        }
        SlashStage::TargetConfirmed => {
            let target = frame.targets.as_slice()[usize::from(frame.target_idx)];
            if frame.cancel_current_target || !state.players[target.index()].alive {
                frame.target_idx += 1;
                frame.stage = SlashStage::TargetSpecified;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return;
            }
            frame.target_transferred = false;
            frame.stage = SlashStage::AwaitJink;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Slash(frame);
            }
            push_trigger_window(state, Timing::TargetConfirmed, state.active_turn_seat, None);
        }
        SlashStage::AwaitJink => {
            if frame.target_transferred {
                frame.target_transferred = false;
                frame.stage = SlashStage::TargetConfirmed;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return;
            }
            let target = frame.targets.as_slice()[usize::from(frame.target_idx)];
            if frame.cancel_current_target || !state.players[target.index()].alive {
                frame.target_idx += 1;
                frame.stage = SlashStage::TargetSpecified;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return;
            }
            if frame.jinks_used == 0
                && let Some(armor_skill) =
                    equip::armor_blocks_slash(state, target, &frame.card_play, frame.ignore_armor)
            {
                sink.emit(GameEvent::SkillTriggered {
                    seat: target,
                    skill_id: armor_skill,
                    timing: Timing::TargetConfirmed,
                });
                frame.target_idx += 1;
                frame.stage = SlashStage::TargetSpecified;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return;
            }
            if frame.cannot_jink {
                frame.dodged = false;
                frame.stage = SlashStage::AfterJink;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return;
            }
            if frame.jinks_used >= frame.jink_required {
                frame.dodged = true;
                frame.stage = SlashStage::AfterJink;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return;
            }
            push_request_card(
                state,
                CardRequest {
                    responder: target,
                    card_kind: RequestCardKind::Jink,
                    respond_kind: RespondKind::Use,
                    source_seat: Some(frame.user),
                    target_seat: Some(target),
                    ignore_armor: frame.ignore_armor,
                    auto_consume: true,
                    allow_lord_chain: true,
                },
            );
        }
        SlashStage::AfterJink => {
            let target = frame.targets.as_slice()[usize::from(frame.target_idx)];
            if frame.dodged && !frame.offset_checked {
                frame.offset_checked = true;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                if state.players[frame.user.index()].alive && state.players[target.index()].alive {
                    match equip::active_weapon(state, frame.user) {
                        Some(CardKind::Axe)
                            if equip::axe_eligible_cards(state, frame.user).len() >= 2 =>
                        {
                            equip::push_axe(state, frame.user, target);
                            return;
                        }
                        Some(CardKind::Blade)
                            if equip::seat_has_slash_in_hand(state, frame.user) =>
                        {
                            // First Slash is definitively dodged; credit Paoxiao before the Blade
                            // follow-up Slash resolves and advance past AfterJink so it is not double-credited.
                            frame.target_idx += 1;
                            frame.stage = SlashStage::TargetSpecified;
                            if let Some(slot) = state.stack.last_mut() {
                                slot.frame = Frame::Slash(frame);
                            }
                            crate::engine::skills::on_slash_dodged(state, frame.user);
                            equip::push_blade(state, frame.user, target);
                            return;
                        }
                        _ => {}
                    }
                }
            }
            let dodged = frame.dodged;
            frame.target_idx += 1;
            frame.stage = SlashStage::TargetSpecified;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Slash(frame);
            }
            if dodged {
                crate::engine::skills::on_slash_dodged(state, frame.user);
            } else if state.players[target.index()].alive {
                let skill_bonus = crate::engine::skills::slash_damage_bonus(
                    state,
                    frame.user,
                    target,
                    &frame.card_play,
                );
                let amount = 1u8
                    .saturating_add(u8::from(frame.drunk_bonus))
                    .saturating_add(skill_bonus);
                let element = frame.card_play.kind.damage_element();
                push_damage(
                    state,
                    Some(frame.user),
                    target,
                    amount,
                    element,
                    frame.ignore_armor,
                    Some(frame.card_play),
                );
            }
        }
        SlashStage::Cleanup => {
            let cards = frame.card_play.cards;
            state.stack.pop();
            push_processing_cards_to_discard(state, cards.as_slice());
        }
    }
}

/// Advance the top `BasicEffectFrame`.
pub(crate) fn step_basic_effect<S: EventSink>(state: &mut GameState, sink: &mut S) {
    let Some(entry) = state.stack.pop() else {
        return;
    };
    let Frame::BasicEffect(frame) = entry.frame else {
        return;
    };

    match frame.kind {
        BasicEffectKind::CleanupOnly => {}
        BasicEffectKind::Heal { amount } => {
            let p = &mut state.players[frame.target.index()];
            if p.alive && p.hp < p.max_hp {
                let healed = (p.max_hp - p.hp).min(amount as i8) as u8;
                if healed > 0 {
                    p.hp += healed as i8;
                    sink.emit(GameEvent::HpRecovered {
                        seat: frame.target,
                        amount: healed,
                    });
                }
            }
        }
        BasicEffectKind::DrinkDrunk => {
            if state.players[frame.actor.index()].alive {
                state.players[frame.actor.index()].drunk = true;
            }
        }
        BasicEffectKind::Draw { count } => {
            if state.players[frame.target.index()].alive {
                push_draw_cards(state, frame.target, count, sink);
            }
        }
    }

    push_processing_cards_to_discard(state, frame.cards.as_slice());
}

/// Advance the top `DamageFrame`.
pub(crate) fn step_damage<S: EventSink>(state: &mut GameState, sink: &mut S) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::Damage(mut frame) = top.frame else {
        return;
    };

    let target = frame.target;
    if frame.prevented || frame.amount == 0 || !state.players[target.index()].alive {
        // Note: if target died mid-ApplyHp (in Dying -> Death), allow ChainPropagate in M1-5;
        // before ApplyHp, dead/prevented/zero damage simply aborts.
        if !matches!(
            frame.stage,
            DamageStage::AfterDamageDealt | DamageStage::AfterDamaged | DamageStage::ChainPropagate
        ) {
            state.stack.pop();
            return;
        }
    }

    match frame.stage {
        DamageStage::BeforeDamage => {
            frame.stage = DamageStage::Modify;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Damage(frame);
            }
            push_trigger_window(state, Timing::BeforeDamage, state.active_turn_seat, None);
        }
        DamageStage::Modify => {
            if !frame.is_chained_propagation
                && frame.from_card.is_some_and(|cp| cp.kind.is_slash())
                && let Some(source) = frame.source
            {
                let paoxiao_bonus =
                    crate::engine::skills::consume_paoxiao_damage_bonus(state, source);
                frame.amount = frame.amount.saturating_add(paoxiao_bonus);
            }
            frame.stage = DamageStage::Taken;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Damage(frame);
            }
            push_trigger_window(state, Timing::DamageModify, state.active_turn_seat, None);
        }
        DamageStage::Taken => {
            frame.stage = DamageStage::ApplyHp;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Damage(frame);
            }
            push_trigger_window(state, Timing::DamageTaken, state.active_turn_seat, None);
        }
        DamageStage::ApplyHp => {
            // Elemental (Fire/Thunder) damage hitting a Chained seat immediately unchains it
            // at the exact moment HP is deducted (before DamageDealt / Dying / AfterDamaged).
            let is_elemental =
                matches!(frame.element, DamageElement::Fire | DamageElement::Thunder);
            if is_elemental && state.players[target.index()].chained {
                state.players[target.index()].chained = false;
                sink.emit(GameEvent::PlayerChainedChanged {
                    seat: target,
                    chained: false,
                });
                if !frame.is_chained_propagation {
                    frame.was_chained_origin = true;
                }
            }
            state.players[target.index()].hp -= frame.amount as i8;
            sink.emit(GameEvent::DamageDealt {
                source: frame.source,
                target,
                amount: frame.amount,
                element: frame.element,
            });
            frame.stage = DamageStage::AfterDamageDealt;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Damage(frame);
            }
            if state.players[target.index()].hp <= 0 {
                push_dying(state, target, frame.source);
            }
        }
        DamageStage::AfterDamageDealt => {
            frame.stage = DamageStage::AfterDamaged;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Damage(frame);
            }
            if frame.source.is_some_and(|s| state.players[s.index()].alive) {
                push_trigger_window(state, Timing::DamageDealt, state.active_turn_seat, None);
            }
        }
        DamageStage::AfterDamaged => {
            frame.stage = DamageStage::ChainPropagate;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Damage(frame);
            }
            if state.players[target.index()].alive {
                push_trigger_window(state, Timing::Damaged, state.active_turn_seat, None);
            }
        }
        DamageStage::ChainPropagate => {
            let should_propagate = damage_has_pending_chain_propagation(&frame);
            let source = frame.source;
            let amount = frame.amount;
            let element = frame.element;
            let from_card = frame.from_card;
            state.stack.pop();
            if should_propagate {
                crate::engine::tricks_multi::push_chain_propagate(
                    state, source, amount, element, from_card,
                );
            }
        }
    }
}

/// Move any of `cards` still in `Zone::ProcessingZone` to `Zone::DiscardPile` via `MoveCards`.
pub(crate) fn push_processing_cards_to_discard(state: &mut GameState, cards: &[CardId]) {
    let moves: Vec<(CardId, Zone, Option<CardKind>)> = cards
        .iter()
        .copied()
        .filter(|&c| state.zones.zone_of(c) == Zone::ProcessingZone)
        .map(|c| (c, Zone::DiscardPile, None))
        .collect();
    if !moves.is_empty() {
        push_move_cards(state, &moves, MoveReason::Rule, None);
    }
}

/// Directly flush any of `cards` still in `Zone::ProcessingZone` to `Zone::DiscardPile` during
/// interrupted LIFO `Cleanup` (never pushes new frames during unwind).
pub(crate) fn cleanup_processing_cards_raw<S: EventSink>(
    state: &mut GameState,
    cards: &[CardId],
    sink: &mut S,
) {
    let mut to_flush = FixedVec::<CardId, 32>::new();
    for &c in cards {
        if state.zones.zone_of(c) == Zone::ProcessingZone {
            let _ = to_flush.try_push(c);
        }
    }
    if !to_flush.is_empty() {
        for &c in to_flush.iter() {
            state.zones.relocate_card_raw(c, Zone::DiscardPile, None);
        }
        sink.emit_with(|| GameEvent::CardsMoved {
            cards: to_flush.as_slice().to_vec(),
            from: Zone::ProcessingZone,
            to: Zone::DiscardPile,
            reason: MoveReason::Cleanup,
        });
    }
}
