//! Basic card resolution, Damage vs LoseHp pipeline, Dying sequential Peach/Alcohol,
//! Death sequence & win-condition priority (M1-2 / #21).

use crate::deck::card_def;
use crate::engine::equip;
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{ActionError, PlayableCardHint, RespondKind};
use crate::queries::{alive_seats_in_order, can_use_slash_in_play_phase, is_valid_card_target};
use crate::skills::{SkillId, Timing};
use crate::state::{
    BasicEffectFrame, BasicEffectKind, DamageFrame, DamageStage, DeathFrame, DeathStage,
    DyingFrame, DyingStage, Frame, GameState, LoseHpFrame, MOVE_BATCH_MAX_CARDS, PendingDecision,
    PendingDecisionKind, SlashFrame, SlashStage, StackEntry, TriggerStage, TriggerWindowFrame,
    TurnStage,
};
use crate::types::{
    CardId, CardKind, CardPlay, DamageElement, EquipSlot, FixedVec, MatchResult, MatchStatus,
    MoveReason, Role, SEAT_COUNT, Seat, Zone,
};

/// Pure uncached computation of playable basic cards for `seat` during `Phase::Play`.
pub(crate) fn compute_playable_basic_cards(state: &GameState, seat: Seat) -> Vec<PlayableCardHint> {
    let mut hints = Vec::new();
    let player = &state.players[seat.index()];
    if !player.alive {
        return hints;
    }

    for &card_id in state.zones.hand(seat) {
        let def = card_def(card_id);
        match def.kind {
            CardKind::Slash | CardKind::FireSlash | CardKind::ThunderSlash => {
                if !can_use_slash_in_play_phase(state, seat) {
                    continue;
                }
                let play = CardPlay::from_physical(card_id);
                let valid_targets: Vec<Seat> = alive_seats_in_order(state, seat)
                    .iter()
                    .copied()
                    .filter(|&t| is_valid_card_target(state, seat, &play, t))
                    .collect();
                if !valid_targets.is_empty() {
                    let max_targets = equip::slash_max_targets(state, seat, &[card_id])
                        .min(valid_targets.len()) as u8;
                    hints.push(PlayableCardHint {
                        card_id,
                        min_targets: 1,
                        max_targets,
                        valid_targets,
                        secondary_targets: Vec::new(),
                        can_recast: false,
                    });
                }
            }
            CardKind::Peach if player.hp < player.max_hp => {
                hints.push(PlayableCardHint {
                    card_id,
                    min_targets: 0,
                    max_targets: 0,
                    valid_targets: Vec::new(),
                    secondary_targets: Vec::new(),
                    can_recast: false,
                });
            }
            CardKind::Alcohol if player.alcohol_used_in_play < 1 && !player.drunk => {
                hints.push(PlayableCardHint {
                    card_id,
                    min_targets: 0,
                    max_targets: 0,
                    valid_targets: Vec::new(),
                    secondary_targets: Vec::new(),
                    can_recast: false,
                });
            }
            _ => {}
        }
    }

    hints
}

/// Validate `Action::UseCard` submitted during `Phase::Play`.
pub(crate) fn validate_play_phase_use_card(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    as_card: Option<CardKind>,
    recast: bool,
    skill_id: Option<SkillId>,
) -> Result<(), ActionError> {
    if recast {
        return Err(ActionError::InvalidCardSelection(
            "recast is not allowed for this card".into(),
        ));
    }
    if let Some(sid) = skill_id {
        return Err(ActionError::InvalidSkillChoice(sid));
    }
    if cards.len() != 1 {
        return Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: 1,
            actual: cards.len() as u8,
        });
    }
    let card_id = cards[0];
    if state.zones.zone_of(card_id) != Zone::Hand(actor) {
        return Err(ActionError::InvalidCardSelection(format!(
            "card {card_id:?} is not in {actor:?}'s hand"
        )));
    }
    let def = card_def(card_id);
    if let Some(k) = as_card
        && k != def.kind
    {
        return Err(ActionError::InvalidCardSelection(format!(
            "cannot treat {:?} as {k:?} without a conversion skill",
            def.kind
        )));
    }

    let play = CardPlay::from_physical(card_id);
    match def.kind {
        CardKind::Slash | CardKind::FireSlash | CardKind::ThunderSlash => {
            if !can_use_slash_in_play_phase(state, actor) {
                return Err(ActionError::InvalidCardSelection(
                    "play-phase slash limit already reached".into(),
                ));
            }
            let max_targets = equip::slash_max_targets(state, actor, cards);
            if targets.is_empty() || targets.len() > max_targets {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "slash requires 1..={max_targets} target(s), got {}",
                    targets.len()
                )));
            }
            for (i, &target) in targets.iter().enumerate() {
                if targets[..i].contains(&target) {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "duplicate slash target {target:?}"
                    )));
                }
                if !is_valid_card_target(state, actor, &play, target) {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "{target:?} is not a valid slash target for {actor:?}"
                    )));
                }
            }
            Ok(())
        }
        CardKind::Peach => {
            let player = &state.players[actor.index()];
            if player.hp >= player.max_hp {
                return Err(ActionError::InvalidCardSelection(
                    "cannot use Peach in PlayPhase at full HP".into(),
                ));
            }
            if !(targets.is_empty() || targets == [actor]) {
                return Err(ActionError::InvalidTargetSelection(
                    "Peach in PlayPhase only targets self".into(),
                ));
            }
            Ok(())
        }
        CardKind::Alcohol => {
            let player = &state.players[actor.index()];
            if player.alcohol_used_in_play >= 1 || player.drunk {
                return Err(ActionError::InvalidCardSelection(
                    "PlayPhase Alcohol limit already reached or already drunk".into(),
                ));
            }
            if !(targets.is_empty() || targets == [actor]) {
                return Err(ActionError::InvalidTargetSelection(
                    "Alcohol in PlayPhase only targets self".into(),
                ));
            }
            Ok(())
        }
        _ => Err(ActionError::InvalidCardSelection(format!(
            "card {:?} is not playable in PlayPhase",
            def.kind
        ))),
    }
}

/// Apply a validated `Action::UseCard` in `Phase::Play`.
pub(crate) fn apply_play_phase_use_card<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    cards: Vec<CardId>,
    targets: Vec<Seat>,
    sink: &mut S,
) {
    let card_id = cards[0];
    let def = card_def(card_id);
    match def.kind {
        CardKind::Slash | CardKind::FireSlash | CardKind::ThunderSlash => {
            state.players[actor.index()].slash_used_in_play = state.players[actor.index()]
                .slash_used_in_play
                .saturating_add(1);
            if targets.len() > 1 && equip::active_weapon(state, actor) == Some(CardKind::Halberd) {
                sink.emit(GameEvent::SkillTriggered {
                    seat: actor,
                    skill_id: SkillId::Halberd,
                    timing: Timing::CardUsing,
                });
            }
            let play = CardPlay::from_physical(card_id);
            push_slash(state, actor, play, &targets, false, false, 1, sink);
        }
        CardKind::Peach => {
            sink.emit_with(|| GameEvent::CardUsed {
                seat: actor,
                kind: CardKind::Peach,
                cards: vec![card_id],
                targets: vec![actor],
            });
            let mut f_cards = FixedVec::new();
            f_cards.push(card_id);
            state
                .stack
                .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                    actor,
                    target: actor,
                    kind: BasicEffectKind::Heal { amount: 1 },
                    cards: f_cards,
                })));
            push_move_cards(
                state,
                &[(card_id, Zone::ProcessingZone, None)],
                MoveReason::Use,
                Some(actor),
            );
        }
        CardKind::Alcohol => {
            state.players[actor.index()].alcohol_used_in_play = state.players[actor.index()]
                .alcohol_used_in_play
                .saturating_add(1);
            sink.emit_with(|| GameEvent::CardUsed {
                seat: actor,
                kind: CardKind::Alcohol,
                cards: vec![card_id],
                targets: vec![actor],
            });
            let mut f_cards = FixedVec::new();
            f_cards.push(card_id);
            state
                .stack
                .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                    actor,
                    target: actor,
                    kind: BasicEffectKind::DrinkDrunk,
                    cards: f_cards,
                })));
            push_move_cards(
                state,
                &[(card_id, Zone::ProcessingZone, None)],
                MoveReason::Use,
                Some(actor),
            );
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

    state.stack.push(StackEntry::new(Frame::Slash(SlashFrame {
        user,
        targets: ordered,
        target_idx: 0,
        card_play,
        stage: SlashStage::MoveToProcessing,
        drunk_bonus,
        ignore_armor,
        is_followup,
        jink_required: jink_required.max(1),
        jinks_used: 0,
        dodged: false,
        cancel_current_target: false,
        eight_diagram_checked: false,
        offset_checked: false,
    })));

    let is_virtual = card_play.source_skill.is_some();
    let moves: Vec<(CardId, Zone, Option<CardKind>)> = card_play
        .cards
        .iter()
        .copied()
        .filter(|&c| state.zones.zone_of(c) != Zone::ProcessingZone)
        .map(|c| {
            let virtual_as = if is_virtual || card_def(c).kind != card_play.kind {
                Some(card_play.kind)
            } else {
                None
            };
            (c, Zone::ProcessingZone, virtual_as)
        })
        .collect();
    if !moves.is_empty() {
        push_move_cards(state, &moves, MoveReason::Use, Some(user));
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
/// prevention, hurt triggers, and elemental chain conduction).
pub fn push_lose_hp(state: &mut GameState, target: Seat, amount: u8) {
    if amount == 0 || !state.players[target.index()].alive {
        return;
    }
    state.stack.push(StackEntry::new(Frame::LoseHp(LoseHpFrame {
        target,
        amount,
    })));
}

/// Inspect the active (topmost non-interrupted) `SlashFrame` on the continuation stack.
pub fn active_slash_frame(state: &GameState) -> Option<&SlashFrame> {
    for entry in state.stack.iter().rev() {
        if entry.interrupted {
            continue;
        }
        if let Frame::Slash(frame) = &entry.frame {
            return Some(frame);
        }
    }
    None
}

/// Mutably access the active (topmost non-interrupted) `SlashFrame` on the continuation stack.
pub fn active_slash_frame_mut(state: &mut GameState) -> Option<&mut SlashFrame> {
    for entry in state.stack.iter_mut().rev() {
        if entry.interrupted {
            continue;
        }
        if let Frame::Slash(frame) = &mut entry.frame {
            return Some(frame);
        }
    }
    None
}

/// Inspect the active (topmost non-interrupted) `DamageFrame` on the continuation stack.
pub fn active_damage_frame(state: &GameState) -> Option<&DamageFrame> {
    for entry in state.stack.iter().rev() {
        if entry.interrupted {
            continue;
        }
        if let Frame::Damage(frame) = &entry.frame {
            return Some(frame);
        }
    }
    None
}

/// Mutably access the active (topmost non-interrupted) `DamageFrame` on the continuation stack.
pub fn active_damage_frame_mut(state: &mut GameState) -> Option<&mut DamageFrame> {
    for entry in state.stack.iter_mut().rev() {
        if entry.interrupted {
            continue;
        }
        if let Frame::Damage(frame) = &mut entry.frame {
            return Some(frame);
        }
    }
    None
}

/// Advance the top `LoseHpFrame`.
pub(crate) fn step_lose_hp<S: EventSink>(state: &mut GameState, sink: &mut S) {
    let Some(entry) = state.stack.pop() else {
        return;
    };
    let Frame::LoseHp(frame) = entry.frame else {
        return;
    };
    if frame.amount == 0 || !state.players[frame.target.index()].alive {
        return;
    }
    state.players[frame.target.index()].hp -= frame.amount as i8;
    sink.emit(GameEvent::HpLost {
        seat: frame.target,
        amount: frame.amount,
    });
    if state.players[frame.target.index()].hp <= 0 {
        push_dying(state, frame.target, None);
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
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::Dying,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
            false
        }
        DyingStage::AskNext => {
            while frame.seat_offset < SEAT_COUNT {
                let asking_seat = Seat((frame.origin_seat.0 + frame.seat_offset) % SEAT_COUNT);
                if !state.players[asking_seat.index()].alive {
                    frame.seat_offset += 1;
                    continue;
                }
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Dying(frame);
                }
                let prompt_id = state.alloc_prompt_id();
                state.pending = PendingDecision {
                    prompt_id,
                    seat: asking_seat,
                    kind: PendingDecisionKind::RespondDying {
                        dying_seat,
                        allow_alcohol: asking_seat == dying_seat,
                        damage_source: frame.damage_source,
                    },
                };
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

/// Push a `DeathFrame` onto the continuation stack.
pub fn push_death(state: &mut GameState, dead_seat: Seat, killer: Option<Seat>) {
    state.stack.push(StackEntry::new(Frame::Death(DeathFrame {
        dead_seat,
        killer,
        stage: DeathStage::RevealAndCheckWin,
    })));
}

/// Inspect the active (topmost non-interrupted) `DeathFrame` on the continuation stack.
pub fn active_death_frame(state: &GameState) -> Option<&DeathFrame> {
    for entry in state.stack.iter().rev() {
        if entry.interrupted {
            continue;
        }
        if let Frame::Death(frame) = &entry.frame {
            return Some(frame);
        }
    }
    None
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
    state.pending = PendingDecision::default();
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
                state.pending = PendingDecision::default();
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
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::BeforeDeath,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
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
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::Death,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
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

/// Apply `Action::Pass` or `Action::SubmitResponse` (Peach / self-Alcohol) to the awaiting `DyingFrame`.
pub(crate) fn apply_dying_response<S: EventSink>(
    state: &mut GameState,
    asking_seat: Seat,
    cards: Option<Vec<CardId>>,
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
            // If `dying_seat` still has hp <= 0 after healing 1 HP, `step_dying` re-prompts this same seat.
            // Dying self-Alcohol heals 1 HP without setting `drunk` and without consuming `alcohol_used_in_play`.
            let kind = card_def(rescue_cards[0]).kind;
            sink.emit_with(|| GameEvent::CardUsed {
                seat: asking_seat,
                kind,
                cards: rescue_cards.clone(),
                targets: vec![dying_seat],
            });
            let mut f_cards = FixedVec::new();
            for &c in &rescue_cards {
                f_cards.push(c);
            }
            state
                .stack
                .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                    actor: asking_seat,
                    target: dying_seat,
                    kind: BasicEffectKind::Heal { amount: 1 },
                    cards: f_cards,
                })));
            let moves: Vec<(CardId, Zone, Option<CardKind>)> = rescue_cards
                .into_iter()
                .map(|c| (c, Zone::ProcessingZone, None))
                .collect();
            push_move_cards(state, &moves, MoveReason::Use, Some(asking_seat));
        }
    }
}

/// Advance the top `SlashFrame`. Returns `true` if awaiting a Jink `RespondCard` decision.
pub(crate) fn step_slash<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::Slash(mut frame) = top.frame else {
        return false;
    };

    match frame.stage {
        SlashStage::MoveToProcessing => {
            frame.stage = SlashStage::TargetSpecified;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Slash(frame);
            }
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::CardUsing,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
            false
        }
        SlashStage::TargetSpecified => {
            if usize::from(frame.target_idx) >= frame.targets.len() {
                frame.stage = SlashStage::Cleanup;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return false;
            }
            let target = frame.targets.as_slice()[usize::from(frame.target_idx)];
            if !state.players[target.index()].alive {
                frame.target_idx += 1;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return false;
            }
            frame.jinks_used = 0;
            frame.dodged = false;
            frame.cancel_current_target = false;
            frame.eight_diagram_checked = false;
            frame.offset_checked = false;
            frame.stage = SlashStage::TargetConfirmed;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Slash(frame);
            }
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::TargetSpecified,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
            false
        }
        SlashStage::TargetConfirmed => {
            let target = frame.targets.as_slice()[usize::from(frame.target_idx)];
            if frame.cancel_current_target || !state.players[target.index()].alive {
                frame.target_idx += 1;
                frame.stage = SlashStage::TargetSpecified;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return false;
            }
            frame.stage = SlashStage::AwaitJink;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Slash(frame);
            }
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::TargetConfirmed,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
            false
        }
        SlashStage::AwaitJink => {
            let target = frame.targets.as_slice()[usize::from(frame.target_idx)];
            if frame.cancel_current_target || !state.players[target.index()].alive {
                frame.target_idx += 1;
                frame.stage = SlashStage::TargetSpecified;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return false;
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
                return false;
            }
            if frame.jinks_used >= frame.jink_required {
                frame.dodged = true;
                frame.stage = SlashStage::AfterJink;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                return false;
            }
            if !frame.eight_diagram_checked
                && equip::active_armor(state, target, frame.ignore_armor)
                    == Some(CardKind::EightDiagram)
            {
                frame.eight_diagram_checked = true;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Slash(frame);
                }
                equip::push_eight_diagram(state, target, RespondKind::Use);
                return false;
            }
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: target,
                kind: PendingDecisionKind::RespondSlashJink {
                    slash_user: frame.user,
                    target,
                },
            };
            true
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
                            return false;
                        }
                        Some(CardKind::Blade)
                            if equip::seat_has_slash_in_hand(state, frame.user) =>
                        {
                            equip::push_blade(state, frame.user, target);
                            return false;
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
            if !dodged && state.players[target.index()].alive {
                let amount = 1 + u8::from(frame.drunk_bonus);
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
            false
        }
        SlashStage::Cleanup => {
            let cards = frame.card_play.cards;
            state.stack.pop();
            push_processing_cards_to_discard(state, cards.as_slice());
            false
        }
    }
}

/// Apply `Action::Pass` or `Action::SubmitResponse` to the awaiting `SlashFrame`.
pub(crate) fn apply_slash_jink_response<S: EventSink>(
    state: &mut GameState,
    target: Seat,
    cards: Option<Vec<CardId>>,
    sink: &mut S,
) {
    let Some(top) = state.stack.last_mut() else {
        return;
    };
    let Frame::Slash(frame) = &mut top.frame else {
        return;
    };

    match cards {
        None => {
            frame.dodged = false;
            frame.stage = SlashStage::AfterJink;
        }
        Some(jink_cards) => {
            sink.emit_with(|| GameEvent::CardUsed {
                seat: target,
                kind: CardKind::Jink,
                cards: jink_cards.clone(),
                targets: Vec::new(),
            });
            frame.jinks_used = frame.jinks_used.saturating_add(1);
            frame.eight_diagram_checked = false;
            if frame.jinks_used >= frame.jink_required {
                frame.dodged = true;
                frame.stage = SlashStage::AfterJink;
            }
            let mut f_cards = FixedVec::new();
            for &c in &jink_cards {
                f_cards.push(c);
            }
            state
                .stack
                .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                    actor: target,
                    target,
                    kind: BasicEffectKind::CleanupOnly,
                    cards: f_cards,
                })));
            let moves: Vec<(CardId, Zone, Option<CardKind>)> = jink_cards
                .into_iter()
                .map(|c| (c, Zone::ProcessingZone, None))
                .collect();
            push_move_cards(state, &moves, MoveReason::Use, Some(target));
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
            DamageStage::AfterDamaged | DamageStage::ChainPropagate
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
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::BeforeDamage,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
        }
        DamageStage::Modify => {
            frame.stage = DamageStage::Taken;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Damage(frame);
            }
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::DamageModify,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
        }
        DamageStage::Taken => {
            frame.stage = DamageStage::ApplyHp;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Damage(frame);
            }
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::DamageTaken,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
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
            frame.stage = DamageStage::AfterDamaged;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Damage(frame);
            }
            if state.players[target.index()].hp <= 0 {
                push_dying(state, target, frame.source);
            }
        }
        DamageStage::AfterDamaged => {
            frame.stage = DamageStage::ChainPropagate;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Damage(frame);
            }
            if state.players[target.index()].alive {
                state
                    .stack
                    .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                        timing: Timing::Damaged,
                        origin_seat: state.active_turn_seat,
                        stage: TriggerStage::PreRefresh,
                        bucket_idx: 0,
                        seat_offset: 0,
                        resolved_mask: 0,
                        move_batch_idx: None,
                    })));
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

/// Shared helper for responding with cards (physical or `Spear` 2-card virtual `Slash`)
/// into `ProcessingZone` followed by `BasicEffectKind::CleanupOnly`.
/// Reused by `apply_duel_slash_response` and `apply_multi_trick_response`.
pub(crate) fn push_card_response_to_processing<S: EventSink>(
    state: &mut GameState,
    responder: Seat,
    resp_cards: Vec<CardId>,
    skill_id: Option<SkillId>,
    sink: &mut S,
) {
    let is_spear = skill_id == Some(SkillId::Spear);
    let resp_kind = if is_spear {
        sink.emit(GameEvent::SkillTriggered {
            seat: responder,
            skill_id: SkillId::Spear,
            timing: Timing::CardUsing,
        });
        CardKind::Slash
    } else {
        card_def(resp_cards[0]).kind
    };
    let virtual_as = if is_spear {
        Some(CardKind::Slash)
    } else {
        None
    };
    sink.emit_with(|| GameEvent::CardResponded {
        seat: responder,
        kind: resp_kind,
        cards: resp_cards.clone(),
    });
    let mut f_cards = FixedVec::new();
    for &c in &resp_cards {
        f_cards.push(c);
    }
    state
        .stack
        .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
            actor: responder,
            target: responder,
            kind: BasicEffectKind::CleanupOnly,
            cards: f_cards,
        })));
    let moves: Vec<(CardId, Zone, Option<CardKind>)> = resp_cards
        .into_iter()
        .map(|c| (c, Zone::ProcessingZone, virtual_as))
        .collect();
    push_move_cards(state, &moves, MoveReason::Respond, Some(responder));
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
