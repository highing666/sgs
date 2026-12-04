pub mod combat;
pub mod draft;
pub mod equip;
pub mod judge;
pub mod movement;
pub mod tricks_multi;
pub mod tricks_single;
pub mod triggers;
pub mod turn;

use crate::deck::card_def;
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, ChooseZoneReason, PlayableCardHint, Prompt, PromptKind, RespondKind,
    StepOutcome, UsableSkillHint, ZoneCardPick,
};
use crate::queries::{alive_seats_in_order, is_valid_card_target};
use crate::skills::SkillId;
use crate::state::{
    ChooseZoneCardFrame, ChooseZoneStage, EQUIP_SLOT_ALL_MASK, Frame, GameState, PendingDecision,
    PendingDecisionKind, PhaseStage, StackEntry,
};
use crate::types::{
    CardId, CardKind, CardPlay, EquipSlot, MatchResult, MatchStatus, MoveReason, Seat,
    SpecialPileKind, Zone,
};
use crate::view::{build_blind_hand_slots, current_prompt, resolve_blind_hand_slot};

pub use combat::{push_damage, push_lose_hp, push_slash};
pub use equip::{
    active_armor, active_weapon, armor_blocks_slash, armor_blocks_trick, push_eight_diagram,
    push_respond_slash,
};
pub use judge::{apply_judge_retrial, push_judge, push_nullify_window};
pub use movement::{push_draw_cards, push_move_cards, reshuffle_discard_into_draw_pile};
pub use tricks_multi::{apply_iron_chain_recast, push_multi_trick};
pub use tricks_single::{can_pindian, push_pindian};

/// Pure uncached computation of all playable cards for `seat` during `Phase::Play`.
pub(crate) fn compute_playable_cards(state: &GameState, seat: Seat) -> Vec<PlayableCardHint> {
    let mut hints = combat::compute_playable_basic_cards(state, seat);
    hints.extend(tricks_single::compute_playable_single_tricks(state, seat));
    hints.extend(judge::compute_playable_delayed_tricks(state, seat));
    hints.extend(tricks_multi::compute_playable_multi_tricks(state, seat));
    hints.extend(equip::compute_playable_equipment_cards(state, seat));
    hints
}

/// Pure uncached computation of all usable active/conversion skills for `seat` during `Phase::Play`.
pub(crate) fn compute_usable_skills(state: &GameState, seat: Seat) -> Vec<UsableSkillHint> {
    equip::compute_usable_equipment_skills(state, seat)
}

fn validate_play_phase_use_card(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    as_card: Option<CardKind>,
    recast: bool,
    skill_id: Option<SkillId>,
) -> Result<(), ActionError> {
    if !recast && skill_id == Some(SkillId::Spear) {
        return equip::validate_spear_play_phase(state, actor, cards, targets, as_card);
    }
    if skill_id.is_none() && cards.len() == 1 && state.zones.zone_of(cards[0]) == Zone::Hand(actor)
    {
        let def = card_def(cards[0]);
        if !recast && tricks_single::is_single_target_trick(def.kind) {
            if let Some(k) = as_card
                && k != def.kind
            {
                return Err(ActionError::InvalidCardSelection(format!(
                    "cannot treat {:?} as {k:?} without a conversion skill",
                    def.kind
                )));
            }
            return tricks_single::validate_play_phase_single_trick(
                state, actor, cards[0], targets,
            );
        }
        if !recast
            && matches!(
                def.kind,
                CardKind::Indulgence | CardKind::SupplyShortage | CardKind::Lightning
            )
        {
            if let Some(k) = as_card
                && k != def.kind
            {
                return Err(ActionError::InvalidCardSelection(format!(
                    "cannot treat {:?} as {k:?} without a conversion skill",
                    def.kind
                )));
            }
            return judge::validate_play_phase_delayed_trick(state, actor, cards[0], targets);
        }
        if tricks_multi::is_multi_trick_kind(def.kind) {
            return tricks_multi::validate_play_phase_multi_trick(
                state, actor, cards[0], targets, as_card, recast,
            );
        }
        if !recast && def.kind.equip_slot().is_some() {
            if let Some(k) = as_card
                && k != def.kind
            {
                return Err(ActionError::InvalidCardSelection(format!(
                    "cannot treat {:?} as {k:?} without a conversion skill",
                    def.kind
                )));
            }
            return equip::validate_play_phase_equipment(state, actor, cards[0], targets);
        }
    }
    combat::validate_play_phase_use_card(state, actor, cards, targets, as_card, recast, skill_id)
}

fn apply_play_phase_use_card<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    cards: Vec<CardId>,
    targets: Vec<Seat>,
    recast: bool,
    skill_id: Option<SkillId>,
    sink: &mut S,
) {
    if skill_id == Some(SkillId::Spear) {
        equip::apply_spear_play_phase(state, actor, cards, targets, sink);
        return;
    }
    let kind = card_def(cards[0]).kind;
    if tricks_single::is_single_target_trick(kind) {
        tricks_single::apply_play_phase_single_trick(state, actor, cards[0], &targets, sink);
    } else if matches!(
        kind,
        CardKind::Indulgence | CardKind::SupplyShortage | CardKind::Lightning
    ) {
        judge::apply_play_phase_delayed_trick(state, actor, cards[0], &targets, sink);
    } else if tricks_multi::is_multi_trick_kind(kind) {
        tricks_multi::apply_play_phase_multi_trick(state, actor, cards[0], &targets, recast, sink);
    } else if kind.equip_slot().is_some() {
        equip::apply_play_phase_equipment(state, actor, cards[0], sink);
    } else {
        combat::apply_play_phase_use_card(state, actor, cards, targets, sink);
    }
}

/// Push a zero-leakage blind-pick `ChooseZoneCard` continuation frame onto the stack.
/// Shared primitive for Snatch (#24), Dismantlement (#24), IceSword (#27), KylinBow (#27), etc.
#[allow(clippy::too_many_arguments)]
pub fn push_choose_zone_card(
    state: &mut GameState,
    chooser: Seat,
    target: Seat,
    allow_hand: bool,
    allow_equip: bool,
    allow_judge: bool,
    destination: Zone,
    move_reason: MoveReason,
) {
    push_choose_zone_card_with_reason(
        state,
        chooser,
        target,
        allow_hand,
        allow_equip,
        allow_judge,
        destination,
        move_reason,
        ChooseZoneReason::SkillPick,
    );
}

/// Push a zero-leakage blind-pick `ChooseZoneCard` continuation frame with an explicit `ChooseZoneReason`.
#[allow(clippy::too_many_arguments)]
pub fn push_choose_zone_card_with_reason(
    state: &mut GameState,
    chooser: Seat,
    target: Seat,
    allow_hand: bool,
    allow_equip: bool,
    allow_judge: bool,
    destination: Zone,
    move_reason: MoveReason,
    reason: ChooseZoneReason,
) {
    push_choose_zone_card_ex(
        state,
        chooser,
        target,
        allow_hand,
        allow_equip,
        allow_judge,
        EQUIP_SLOT_ALL_MASK,
        reason,
        destination,
        move_reason,
    );
}

/// Push a `ChooseZoneCard` continuation frame with an explicit `equip_slot_mask` and `ChooseZoneReason`
/// (e.g. `KylinBow` horses-only or `IceSword` Hand/EquipmentZone blind discard).
#[allow(clippy::too_many_arguments)]
pub fn push_choose_zone_card_ex(
    state: &mut GameState,
    chooser: Seat,
    target: Seat,
    allow_hand: bool,
    allow_equip: bool,
    allow_judge: bool,
    equip_slot_mask: u8,
    reason: ChooseZoneReason,
    destination: Zone,
    move_reason: MoveReason,
) {
    state.stack.push(StackEntry::new(Frame::ChooseZoneCard(
        ChooseZoneCardFrame {
            chooser,
            target,
            allow_hand,
            allow_equip,
            allow_judge,
            equip_slot_mask,
            reason,
            destination,
            move_reason,
            stage: ChooseZoneStage::Prompt,
            picked_card: None,
        },
    )));
}

/// Mark frames from stack top down to (and including) the nearest boundary frame as `interrupted`
/// so `step_until_decision` unwinds them strictly LIFO executing each frame's `Cleanup` without panic.
pub fn interrupt_to_boundary(state: &mut GameState) {
    state.pending = PendingDecision::default();
    state.pending_blind_map.clear();
    for entry in state.stack.iter_mut().rev() {
        entry.interrupted = true;
        if entry.is_boundary {
            break;
        }
    }
}

/// Synchronous stepping loop (ADR-0004): advances the explicit continuation stack until
/// either a unique active decision `Prompt` is needed or the match terminates.
pub fn step_until_decision<S: EventSink>(state: &mut GameState, sink: &mut S) -> StepOutcome {
    loop {
        if state.status == MatchStatus::Finished {
            // Drain any remaining interrupted cleanup frames strictly LIFO before returning Finished.
            while let Some(top) = state.stack.pop() {
                if top.interrupted {
                    cleanup_frame(state, top.frame, sink);
                }
            }
            return StepOutcome::Finished(state.result.unwrap_or(MatchResult::DrawByTurnLimit));
        }

        if let Some(prompt) = current_prompt(state) {
            return StepOutcome::NeedDecision(prompt);
        }

        let Some(&top) = state.stack.last() else {
            // Safety fallback if stack emptied while playing
            state.status = MatchStatus::Finished;
            let result = state.result.unwrap_or(MatchResult::DrawByTurnLimit);
            state.result = Some(result);
            return StepOutcome::Finished(result);
        };

        if top.interrupted {
            let entry = state.stack.pop().expect("stack non-empty");
            cleanup_frame(state, entry.frame, sink);
            continue;
        }

        match top.frame {
            Frame::Draft(_) => {
                if draft::step_draft(state)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::Turn(_) => turn::step_turn(state, sink),
            Frame::Phase(_) => {
                if turn::step_phase(state, sink)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::MoveCards(_) => movement::step_move_cards(state, sink),
            Frame::TriggerWindow(_) => {
                if triggers::step_trigger_window(state, sink)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::ChooseZoneCard(_) => {
                if step_choose_zone_card(state)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::CleanupBarrier(_) => {
                // Normal (non-interrupted) completion executes the same barrier cleanup LIFO.
                let entry = state.stack.pop().expect("stack non-empty");
                cleanup_frame(state, entry.frame, sink);
            }
            Frame::Slash(_) => {
                if combat::step_slash(state, sink)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::BasicEffect(_) => combat::step_basic_effect(state, sink),
            Frame::Damage(_) => combat::step_damage(state, sink),
            Frame::LoseHp(_) => combat::step_lose_hp(state, sink),
            Frame::Dying(_) => {
                if combat::step_dying(state, sink)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::Death(_) => combat::step_death(state, sink),
            Frame::Nullify(_) => {
                if judge::step_nullify(state, sink)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::Judge(_) => judge::step_judge(state, sink),
            Frame::Retrial(_) => {
                if judge::step_retrial(state)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::DelayedTrick(_) => judge::step_delayed_trick(state, sink),
            Frame::EightDiagram(_) => {
                if equip::step_eight_diagram(state, sink)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::MultiTrick(_) => {
                if tricks_multi::step_multi_trick(state, sink)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::ChainPropagate(_) => tricks_multi::step_chain_propagate(state),
            Frame::SingleTrick(_) => {
                if tricks_single::step_single_trick(state, sink)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::Pindian(_) => {
                if tricks_single::step_pindian(state, sink)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::RespondSlash(_) => {
                if equip::step_respond_slash(state)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::DoubleSwords(_) => {
                if equip::step_double_swords(state, sink)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::Blade(_) => {
                if equip::step_blade(state)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::Axe(_) => {
                if equip::step_axe(state)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::IceSword(_) => equip::step_ice_sword(state),
        }
    }
}

fn step_choose_zone_card(state: &mut GameState) -> bool {
    let Some(top) = state.stack.last_mut() else {
        return false;
    };
    let Frame::ChooseZoneCard(frame) = &mut top.frame else {
        return false;
    };

    match frame.stage {
        ChooseZoneStage::Prompt => {
            let chooser = frame.chooser;
            let target = frame.target;
            let equip_slot_mask = frame.equip_slot_mask;
            let reason = frame.reason;
            let allow_hand = frame.allow_hand && !state.zones.hand(target).is_empty();
            let allow_equip = frame.allow_equip
                && EquipSlot::ALL.iter().any(|&slot| {
                    (equip_slot_mask & (1 << slot.index())) != 0
                        && state.zones.equip(target, slot).is_some()
                });
            let allow_judge = frame.allow_judge && !state.zones.judge_zone(target).is_empty();

            if !allow_hand && !allow_equip && !allow_judge {
                state.stack.pop();
                return false;
            }

            if allow_hand {
                let _ = build_blind_hand_slots(state, target);
            } else {
                state.pending_blind_map.clear();
            }

            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: chooser,
                kind: PendingDecisionKind::ChooseZoneCard {
                    target,
                    allow_hand,
                    allow_equip,
                    allow_judge,
                    equip_slot_mask,
                    reason,
                },
            };
            true
        }
        ChooseZoneStage::Resolved => {
            let picked = frame.picked_card;
            let destination = frame.destination;
            let reason = frame.move_reason;
            let chooser = frame.chooser;
            state.stack.pop();
            state.pending_blind_map.clear();
            if let Some(card_id) = picked {
                push_move_cards(
                    state,
                    &[(card_id, destination, None)],
                    reason,
                    Some(chooser),
                );
            }
            false
        }
    }
}

/// Panic-free LIFO `Cleanup` executed when unwinding interrupted frames (ADR-0004).
fn cleanup_frame<S: EventSink>(state: &mut GameState, frame: Frame, sink: &mut S) {
    match frame {
        Frame::Draft(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "draft".to_owned(),
            });
        }
        Frame::MoveCards(f) => {
            state.free_move_batch(f.batch_idx);
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "move_cards".to_owned(),
            });
        }
        Frame::CleanupBarrier(f) => {
            if f.flush_processing && !state.zones.processing_zone.is_empty() {
                let cards: Vec<CardId> = state.zones.processing_zone.iter().copied().collect();
                for &c in &cards {
                    state.zones.relocate_card_raw(c, Zone::DiscardPile, None);
                }
                sink.emit(GameEvent::CardsMoved {
                    cards,
                    from: Zone::ProcessingZone,
                    to: Zone::DiscardPile,
                    reason: MoveReason::Cleanup,
                });
            }
            if let Some(seat) = f.return_qianxun_seat {
                let qx_cards: Vec<CardId> = state
                    .zones
                    .special_pile_iter(seat, SpecialPileKind::Qianxun)
                    .collect();
                if !qx_cards.is_empty() {
                    for &c in &qx_cards {
                        state.zones.relocate_card_raw(c, Zone::Hand(seat), None);
                    }
                    sink.emit(GameEvent::CardsMoved {
                        cards: qx_cards,
                        from: Zone::SpecialPile(seat, SpecialPileKind::Qianxun),
                        to: Zone::Hand(seat),
                        reason: MoveReason::Cleanup,
                    });
                }
            }
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: format!("barrier_{}", f.label_id),
            });
        }
        Frame::Turn(f) => {
            turn::reset_turn_scoped_flags(state, f.seat);
            state.active_phase = None;
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "turn".to_owned(),
            });
        }
        Frame::Phase(_) => {
            state.active_phase = None;
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "phase".to_owned(),
            });
        }
        Frame::ChooseZoneCard(_) => {
            state.pending_blind_map.clear();
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "choose_zone_card".to_owned(),
            });
        }
        Frame::TriggerWindow(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "trigger_window".to_owned(),
            });
        }
        Frame::Slash(f) => {
            combat::cleanup_processing_cards_raw(state, f.card_play.cards.as_slice(), sink);
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "slash".to_owned(),
            });
        }
        Frame::BasicEffect(f) => {
            combat::cleanup_processing_cards_raw(state, f.cards.as_slice(), sink);
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "basic_effect".to_owned(),
            });
        }
        Frame::Damage(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "damage".to_owned(),
            });
        }
        Frame::LoseHp(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "lose_hp".to_owned(),
            });
        }
        Frame::Dying(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "dying".to_owned(),
            });
        }
        Frame::Death(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "death".to_owned(),
            });
        }
        Frame::Nullify(f) => {
            combat::cleanup_processing_cards_raw(state, f.in_flight_cards.as_slice(), sink);
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "nullify".to_owned(),
            });
        }
        Frame::Judge(f) => {
            if let Some(c) = f.card_id {
                combat::cleanup_processing_cards_raw(state, &[c], sink);
            }
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "judge".to_owned(),
            });
        }
        Frame::Retrial(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "retrial".to_owned(),
            });
        }
        Frame::DelayedTrick(f) => {
            combat::cleanup_processing_cards_raw(state, &[f.card_id], sink);
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "delayed_trick".to_owned(),
            });
        }
        Frame::EightDiagram(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "eight_diagram".to_owned(),
            });
        }
        Frame::MultiTrick(f) => {
            let mut to_flush = Vec::new();
            for &c in f.amazing_grace_pool.iter() {
                to_flush.push(c);
            }
            for &c in f.card_play.cards.iter() {
                to_flush.push(c);
            }
            combat::cleanup_processing_cards_raw(state, &to_flush, sink);
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "multi_trick".to_owned(),
            });
        }
        Frame::ChainPropagate(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "chain_propagate".to_owned(),
            });
        }
        Frame::SingleTrick(f) => {
            combat::cleanup_processing_cards_raw(state, f.card_play.cards.as_slice(), sink);
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "single_trick".to_owned(),
            });
        }
        Frame::Pindian(f) => {
            let mut in_flight = crate::types::FixedVec::<CardId, 2>::new();
            if let Some(c) = f.initiator_card {
                in_flight.push(c);
            }
            if let Some(c) = f.target_card {
                in_flight.push(c);
            }
            combat::cleanup_processing_cards_raw(state, in_flight.as_slice(), sink);
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "pindian".to_owned(),
            });
        }
        Frame::RespondSlash(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "respond_slash".to_owned(),
            });
        }
        Frame::DoubleSwords(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "double_swords".to_owned(),
            });
        }
        Frame::Blade(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "blade".to_owned(),
            });
        }
        Frame::Axe(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "axe".to_owned(),
            });
        }
        Frame::IceSword(_) => {
            sink.emit(GameEvent::CascadeCleanupExecuted {
                frame_label: "ice_sword".to_owned(),
            });
        }
    }
}

/// Exact rules validation for ANY `Prompt` (including combinatorial windows, ADR-0005).
pub fn validate_action(
    state: &GameState,
    prompt: &Prompt,
    action: &Action,
) -> Result<(), ActionError> {
    if state.status == MatchStatus::Finished {
        return Err(ActionError::MatchAlreadyFinished);
    }
    if !state.pending.is_active() || state.pending.prompt_id != prompt.id {
        return Err(ActionError::NoActivePrompt);
    }

    match &prompt.kind {
        PromptKind::PlayPhase { .. } => match action {
            Action::EndPlayPhase => Ok(()),
            Action::UseCard {
                cards,
                targets,
                as_card,
                recast,
                skill_id,
            } => validate_play_phase_use_card(
                state,
                prompt.seat,
                cards,
                targets,
                *as_card,
                *recast,
                *skill_id,
            ),
            Action::UseActiveSkill {
                skill_id,
                cards,
                targets,
                option,
            } => {
                if *skill_id == SkillId::Spear && option.is_none() {
                    equip::validate_spear_play_phase(
                        state,
                        prompt.seat,
                        cards,
                        targets,
                        Some(CardKind::Slash),
                    )
                } else {
                    Err(ActionError::InvalidSkillChoice(*skill_id))
                }
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        PromptKind::SelectCards {
            min_count,
            max_count,
            allow_pass,
            selectable_cards,
            ..
        } => match action {
            Action::Pass => {
                if *allow_pass {
                    Ok(())
                } else {
                    Err(ActionError::PassNotAllowed)
                }
            }
            Action::ConfirmCards { cards } => {
                let len = cards.len();
                if len < usize::from(*min_count) || len > usize::from(*max_count) {
                    return Err(ActionError::CardCountOutOfRange {
                        min: *min_count,
                        max: *max_count,
                        actual: len as u8,
                    });
                }
                for (i, &c) in cards.iter().enumerate() {
                    if cards[..i].contains(&c) {
                        return Err(ActionError::DuplicateCard(c));
                    }
                    if !selectable_cards.contains(&c) {
                        return Err(ActionError::InvalidCardSelection(format!(
                            "card {c:?} is not selectable"
                        )));
                    }
                }
                Ok(())
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        PromptKind::ChooseTriggerSkill { options, .. } => match action {
            Action::Pass => Ok(()),
            Action::TriggerSkill { skill_id } => {
                if options.iter().any(|o| o.skill_id == *skill_id) {
                    Ok(())
                } else {
                    Err(ActionError::InvalidSkillChoice(*skill_id))
                }
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        PromptKind::ChooseZoneCard {
            target,
            hand_slots,
            equips,
            allow_hand,
            allow_equip,
            allow_judge,
            ..
        } => match action {
            Action::PickZoneCard { pick } => match pick {
                ZoneCardPick::Hand { slot } => {
                    if !*allow_hand {
                        return Err(ActionError::InvalidZonePick("hand pick not allowed".into()));
                    }
                    if !hand_slots.contains(slot) || resolve_blind_hand_slot(state, *slot).is_none()
                    {
                        return Err(ActionError::InvalidZonePick(format!(
                            "invalid hidden hand slot {slot:?}"
                        )));
                    }
                    Ok(())
                }
                ZoneCardPick::Equip { slot } => {
                    if !*allow_equip {
                        return Err(ActionError::InvalidZonePick(
                            "equip pick not allowed".into(),
                        ));
                    }
                    let Some(equip_id) = state.zones.equip(*target, *slot) else {
                        return Err(ActionError::InvalidZonePick(format!(
                            "equip slot {slot:?} is empty"
                        )));
                    };
                    if !equips.iter().any(|cv| cv.id == equip_id) {
                        return Err(ActionError::InvalidZonePick(format!(
                            "equip slot {slot:?} is not eligible for this pick"
                        )));
                    }
                    Ok(())
                }
                ZoneCardPick::Judge { index } => {
                    if !*allow_judge {
                        return Err(ActionError::InvalidZonePick(
                            "judge pick not allowed".into(),
                        ));
                    }
                    if usize::from(*index) >= state.zones.judge_zone(*target).len() {
                        return Err(ActionError::InvalidZonePick(format!(
                            "judge index {index} out of bounds"
                        )));
                    }
                    Ok(())
                }
            },
            _ => Err(ActionError::WrongActionForPrompt),
        },
        PromptKind::ChooseOption { options, .. } => match action {
            Action::SelectOption { option_index } => {
                if options.iter().any(|o| o.index == *option_index) {
                    Ok(())
                } else {
                    Err(ActionError::InvalidOptionIndex(*option_index))
                }
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        PromptKind::DraftLord { candidates } | PromptKind::DraftOther { candidates, .. } => {
            match action {
                Action::PickGeneral { general_id } if candidates.contains(general_id) => Ok(()),
                Action::PickGeneral { .. } => Err(ActionError::InvalidCardSelection(
                    "general not in pool".into(),
                )),
                _ => Err(ActionError::WrongActionForPrompt),
            }
        }
        PromptKind::RespondCard {
            respond_kind,
            required_cards,
            min_count,
            max_count,
            allow_pass,
            dying_ctx,
            ..
        } => match action {
            Action::Pass if *allow_pass => Ok(()),
            Action::Pass => Err(ActionError::PassNotAllowed),
            Action::SubmitResponse {
                cards,
                as_card,
                skill_id,
            } => {
                if let Some(sid) = *skill_id {
                    if sid == SkillId::Spear {
                        if equip::active_weapon(state, prompt.seat) != Some(CardKind::Spear)
                            || !matches!(respond_kind, RespondKind::Use | RespondKind::Respond)
                            || !required_cards.contains(&CardKind::Slash)
                        {
                            return Err(ActionError::InvalidSkillChoice(SkillId::Spear));
                        }
                        if let Some(k) = as_card
                            && *k != CardKind::Slash
                        {
                            return Err(ActionError::InvalidCardSelection(format!(
                                "Spear only converts into Normal Slash, got {k:?}"
                            )));
                        }
                        return equip::validate_spear_hand_pair(state, prompt.seat, cards);
                    }
                    return Err(ActionError::InvalidSkillChoice(sid));
                }
                let len = cards.len();
                if len < usize::from(*min_count) || len > usize::from(*max_count) {
                    return Err(ActionError::CardCountOutOfRange {
                        min: *min_count,
                        max: *max_count,
                        actual: len as u8,
                    });
                }
                for (i, &c) in cards.iter().enumerate() {
                    if cards[..i].contains(&c) {
                        return Err(ActionError::DuplicateCard(c));
                    }
                    if state.zones.zone_of(c) != Zone::Hand(prompt.seat) {
                        return Err(ActionError::InvalidCardSelection(format!(
                            "card {c:?} is not in {:?}'s hand",
                            prompt.seat
                        )));
                    }
                }
                let def = card_def(cards[0]);
                let effective_kind = as_card.unwrap_or(def.kind);
                if effective_kind != def.kind {
                    return Err(ActionError::InvalidCardSelection(format!(
                        "cannot treat {:?} as {effective_kind:?} without a skill",
                        def.kind
                    )));
                }
                if !required_cards.contains(&effective_kind) {
                    return Err(ActionError::InvalidCardSelection(format!(
                        "card {effective_kind:?} does not match required {required_cards:?}"
                    )));
                }
                if let Some(dying) = dying_ctx
                    && effective_kind == CardKind::Alcohol
                    && !dying.allow_alcohol
                {
                    return Err(ActionError::InvalidCardSelection(
                        "only the dying seat may use Alcohol".into(),
                    ));
                }
                Ok(())
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        PromptKind::SelectTargets {
            min_count,
            max_count,
            allow_pass,
            eligible_targets,
            ..
        } => match action {
            Action::Pass if *allow_pass => Ok(()),
            Action::Pass => Err(ActionError::PassNotAllowed),
            Action::ConfirmTargets { targets } => {
                let len = targets.len();
                if len < usize::from(*min_count) || len > usize::from(*max_count) {
                    return Err(ActionError::InvalidTargetSelection(
                        "count out of range".into(),
                    ));
                }
                for (i, &t) in targets.iter().enumerate() {
                    if targets[..i].contains(&t) || !eligible_targets.contains(&t) {
                        return Err(ActionError::InvalidTargetSelection(format!(
                            "invalid target {t:?}"
                        )));
                    }
                }
                Ok(())
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        PromptKind::GuanxingArrange { cards } => match action {
            Action::SubmitGuanxing { top, bottom } => {
                if top.len() + bottom.len() != cards.len() {
                    return Err(ActionError::InvalidCardSelection(
                        "guanxing card count mismatch".into(),
                    ));
                }
                Ok(())
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        PromptKind::DistributeCards { .. } => match action {
            Action::SubmitDistribution { .. } => Ok(()),
            _ => Err(ActionError::WrongActionForPrompt),
        },
    }
}

/// Enumerate legal actions for bounded decision windows (ADR-0005).
/// Combinatorial windows (e.g. large discard combinations) populate a deterministic subset or
/// rely on `validate_action` for arbitrary legal submissions.
pub fn legal_actions(state: &GameState, prompt: &Prompt, out: &mut Vec<Action>) {
    out.clear();
    match &prompt.kind {
        PromptKind::PlayPhase {
            playable_cards,
            usable_skills,
        } => {
            for hint in playable_cards {
                if hint.can_recast {
                    out.push(Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: Vec::new(),
                        as_card: None,
                        recast: true,
                        skill_id: None,
                    });
                }
                if hint.min_targets == 0 && hint.max_targets == 0 {
                    out.push(Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: Vec::new(),
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    });
                } else if !hint.secondary_targets.is_empty() {
                    for col in &hint.secondary_targets {
                        for &victim in &col.valid_slash_targets {
                            out.push(Action::UseCard {
                                cards: vec![hint.card_id],
                                targets: vec![col.weapon_holder, victim],
                                as_card: None,
                                recast: false,
                                skill_id: None,
                            });
                        }
                    }
                } else if hint.min_targets == 1 && hint.max_targets >= 1 {
                    for &target in &hint.valid_targets {
                        out.push(Action::UseCard {
                            cards: vec![hint.card_id],
                            targets: vec![target],
                            as_card: None,
                            recast: false,
                            skill_id: None,
                        });
                    }
                    if hint.max_targets >= 2 {
                        let mut added = 0usize;
                        'pair_loop: for i in 0..hint.valid_targets.len() {
                            for j in (i + 1)..hint.valid_targets.len() {
                                out.push(Action::UseCard {
                                    cards: vec![hint.card_id],
                                    targets: vec![hint.valid_targets[i], hint.valid_targets[j]],
                                    as_card: None,
                                    recast: false,
                                    skill_id: None,
                                });
                                added += 1;
                                if added >= 28 {
                                    break 'pair_loop;
                                }
                            }
                        }
                    }
                    if hint.max_targets >= 3 {
                        let mut added = 0usize;
                        'triple_loop: for i in 0..hint.valid_targets.len() {
                            for j in (i + 1)..hint.valid_targets.len() {
                                for k in (j + 1)..hint.valid_targets.len() {
                                    out.push(Action::UseCard {
                                        cards: vec![hint.card_id],
                                        targets: vec![
                                            hint.valid_targets[i],
                                            hint.valid_targets[j],
                                            hint.valid_targets[k],
                                        ],
                                        as_card: None,
                                        recast: false,
                                        skill_id: None,
                                    });
                                    added += 1;
                                    if added >= 16 {
                                        break 'triple_loop;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if usable_skills.iter().any(|s| s.skill_id == SkillId::Spear) {
                let hand = state.zones.hand(prompt.seat);
                let dummy = CardPlay::from_virtual(CardKind::Slash, &[], Some(SkillId::Spear));
                let targets: Vec<Seat> = alive_seats_in_order(state, prompt.seat)
                    .iter()
                    .copied()
                    .filter(|&t| is_valid_card_target(state, prompt.seat, &dummy, t))
                    .collect();
                let mut added = 0usize;
                'spear_loop: for i in 0..hand.len() {
                    for j in (i + 1)..hand.len() {
                        for &target in &targets {
                            out.push(Action::UseCard {
                                cards: vec![hand[i], hand[j]],
                                targets: vec![target],
                                as_card: Some(CardKind::Slash),
                                recast: false,
                                skill_id: Some(SkillId::Spear),
                            });
                            added += 1;
                            if added >= 32 {
                                break 'spear_loop;
                            }
                        }
                    }
                }
            }
            out.push(Action::EndPlayPhase);
        }
        PromptKind::ChooseTriggerSkill { options, .. } => {
            for opt in options {
                out.push(Action::TriggerSkill {
                    skill_id: opt.skill_id,
                });
            }
            out.push(Action::Pass);
        }
        PromptKind::ChooseZoneCard {
            target,
            hand_slots,
            equips,
            allow_hand,
            allow_equip,
            allow_judge,
            ..
        } => {
            if *allow_hand {
                for &slot in hand_slots {
                    out.push(Action::PickZoneCard {
                        pick: ZoneCardPick::Hand { slot },
                    });
                }
            }
            if *allow_equip {
                for slot in EquipSlot::ALL {
                    if let Some(equip_id) = state.zones.equip(*target, slot)
                        && equips.iter().any(|cv| cv.id == equip_id)
                    {
                        out.push(Action::PickZoneCard {
                            pick: ZoneCardPick::Equip { slot },
                        });
                    }
                }
            }
            if *allow_judge {
                for idx in 0..state.zones.judge_zone(*target).len() {
                    out.push(Action::PickZoneCard {
                        pick: ZoneCardPick::Judge { index: idx as u8 },
                    });
                }
            }
        }
        PromptKind::ChooseOption { options, .. } => {
            for opt in options {
                out.push(Action::SelectOption {
                    option_index: opt.index,
                });
            }
        }
        PromptKind::SelectCards {
            min_count,
            max_count,
            allow_pass,
            selectable_cards,
            is_combinatorial,
            ..
        } => {
            if *allow_pass {
                out.push(Action::Pass);
            }
            let min = usize::from(*min_count);
            let max = usize::from(*max_count);
            if *is_combinatorial {
                // Emit one canonical deterministic fallback for smoke/default callers;
                // sgs-ai generates Top-K structured candidates validated by `validate_action`.
                if selectable_cards.len() >= min {
                    out.push(Action::ConfirmCards {
                        cards: selectable_cards[..min].to_vec(),
                    });
                }
            } else {
                let mut cur = Vec::new();
                enumerate_combinations(selectable_cards, 0, min, max, &mut cur, out, 64);
            }
        }
        PromptKind::DraftLord { candidates } | PromptKind::DraftOther { candidates, .. } => {
            for &general_id in candidates {
                out.push(Action::PickGeneral { general_id });
            }
        }
        PromptKind::RespondCard {
            respond_kind,
            required_cards,
            min_count,
            max_count,
            allow_pass,
            dying_ctx,
            ..
        } => {
            if *min_count == 1 && *max_count == 1 {
                for &card_id in state.zones.hand(prompt.seat) {
                    let kind = card_def(card_id).kind;
                    if !required_cards.contains(&kind) {
                        continue;
                    }
                    if let Some(dying) = dying_ctx
                        && kind == CardKind::Alcohol
                        && !dying.allow_alcohol
                    {
                        continue;
                    }
                    out.push(Action::SubmitResponse {
                        cards: vec![card_id],
                        as_card: None,
                        skill_id: None,
                    });
                }
            }
            if matches!(respond_kind, RespondKind::Use | RespondKind::Respond)
                && required_cards.contains(&CardKind::Slash)
                && equip::active_weapon(state, prompt.seat) == Some(CardKind::Spear)
            {
                let hand = state.zones.hand(prompt.seat);
                let mut added = 0usize;
                'spear_resp: for i in 0..hand.len() {
                    for j in (i + 1)..hand.len() {
                        out.push(Action::SubmitResponse {
                            cards: vec![hand[i], hand[j]],
                            as_card: Some(CardKind::Slash),
                            skill_id: Some(SkillId::Spear),
                        });
                        added += 1;
                        if added >= 16 {
                            break 'spear_resp;
                        }
                    }
                }
            }
            if *allow_pass {
                out.push(Action::Pass);
            }
        }
        PromptKind::SelectTargets {
            min_count,
            max_count,
            allow_pass,
            eligible_targets,
            ..
        } => {
            if *allow_pass {
                out.push(Action::Pass);
            }
            if *min_count == 1 && *max_count == 1 {
                for &t in eligible_targets {
                    out.push(Action::ConfirmTargets { targets: vec![t] });
                }
            }
        }
        PromptKind::GuanxingArrange { cards } => {
            out.push(Action::SubmitGuanxing {
                top: cards.iter().map(|c| c.id).collect(),
                bottom: Vec::new(),
            });
        }
        PromptKind::DistributeCards { .. } => {
            out.push(Action::SubmitDistribution {
                assignments: Vec::new(),
            });
        }
    }
}

fn enumerate_combinations(
    pool: &[CardId],
    start: usize,
    min: usize,
    max: usize,
    cur: &mut Vec<CardId>,
    out: &mut Vec<Action>,
    cap: usize,
) {
    if out.len() >= cap {
        return;
    }
    if cur.len() >= min && cur.len() <= max {
        out.push(Action::ConfirmCards { cards: cur.clone() });
        if out.len() >= cap {
            return;
        }
    }
    if cur.len() == max {
        return;
    }
    for i in start..pool.len() {
        cur.push(pool[i]);
        enumerate_combinations(pool, i + 1, min, max, cur, out, cap);
        cur.pop();
        if out.len() >= cap {
            return;
        }
    }
}

/// Validate and apply a semantic atomic `Action` to the currently active `Prompt`.
pub fn apply_action<S: EventSink>(
    state: &mut GameState,
    action: Action,
    sink: &mut S,
) -> Result<(), ActionError> {
    let prompt = current_prompt(state).ok_or(ActionError::NoActivePrompt)?;
    validate_action(state, &prompt, &action)?;

    let actor = prompt.seat;
    state.frame_seq += 1;

    match (state.pending.kind, action) {
        (
            PendingDecisionKind::DraftLord { .. } | PendingDecisionKind::DraftOther { .. },
            Action::PickGeneral { general_id },
        ) => {
            state.pending = PendingDecision::default();
            draft::apply_draft_pick(state, actor, general_id, sink);
        }
        (PendingDecisionKind::PlayPhase, Action::EndPlayPhase) => {
            state.pending = PendingDecision::default();
            if let Some(top) = state.stack.last_mut()
                && let Frame::Phase(frame) = &mut top.frame
            {
                frame.stage = PhaseStage::Exit;
            }
        }
        (
            PendingDecisionKind::PlayPhase,
            Action::UseCard {
                cards,
                targets,
                recast,
                skill_id,
                ..
            },
        ) => {
            state.pending = PendingDecision::default();
            apply_play_phase_use_card(state, actor, cards, targets, recast, skill_id, sink);
        }
        (
            PendingDecisionKind::PlayPhase,
            Action::UseActiveSkill {
                skill_id: SkillId::Spear,
                cards,
                targets,
                ..
            },
        ) => {
            state.pending = PendingDecision::default();
            equip::apply_spear_play_phase(state, actor, cards, targets, sink);
        }
        (PendingDecisionKind::RespondSlash { .. }, Action::Pass) => {
            state.pending = PendingDecision::default();
            equip::apply_respond_slash(state, actor, None, None, sink);
        }
        (
            PendingDecisionKind::RespondSlash { .. },
            Action::SubmitResponse {
                cards, skill_id, ..
            },
        ) => {
            state.pending = PendingDecision::default();
            equip::apply_respond_slash(state, actor, Some(cards), skill_id, sink);
        }
        (PendingDecisionKind::RespondSlashJink { target, .. }, Action::Pass) => {
            state.pending = PendingDecision::default();
            combat::apply_slash_jink_response(state, target, None, sink);
        }
        (
            PendingDecisionKind::RespondSlashJink { target, .. },
            Action::SubmitResponse { cards, .. },
        ) => {
            state.pending = PendingDecision::default();
            combat::apply_slash_jink_response(state, target, Some(cards), sink);
        }
        (PendingDecisionKind::RespondDying { .. }, Action::Pass) => {
            state.pending = PendingDecision::default();
            combat::apply_dying_response(state, actor, None, sink);
        }
        (PendingDecisionKind::RespondDying { .. }, Action::SubmitResponse { cards, .. }) => {
            state.pending = PendingDecision::default();
            combat::apply_dying_response(state, actor, Some(cards), sink);
        }
        (PendingDecisionKind::RespondNullify { .. }, Action::Pass) => {
            state.pending = PendingDecision::default();
            judge::apply_nullify_response(state, actor, None, sink);
        }
        (PendingDecisionKind::RespondNullify { .. }, Action::SubmitResponse { cards, .. }) => {
            state.pending = PendingDecision::default();
            judge::apply_nullify_response(state, actor, Some(cards), sink);
        }
        (PendingDecisionKind::RespondMultiTrick { target, .. }, Action::Pass) => {
            state.pending = PendingDecision::default();
            tricks_multi::apply_multi_trick_response(state, target, None, None, sink);
        }
        (
            PendingDecisionKind::RespondMultiTrick { target, .. },
            Action::SubmitResponse {
                cards, skill_id, ..
            },
        ) => {
            state.pending = PendingDecision::default();
            tricks_multi::apply_multi_trick_response(state, target, Some(cards), skill_id, sink);
        }
        (PendingDecisionKind::SelectAmazingGraceCard, Action::ConfirmCards { cards }) => {
            state.pending = PendingDecision::default();
            if let Some(&chosen) = cards.first() {
                tricks_multi::apply_amazing_grace_pick(state, actor, chosen);
            }
        }
        (PendingDecisionKind::SelectRetrialCard { .. }, Action::Pass) => {
            state.pending = PendingDecision::default();
            judge::apply_retrial_selection(state, actor, None, sink);
        }
        (PendingDecisionKind::SelectRetrialCard { .. }, Action::ConfirmCards { cards }) => {
            state.pending = PendingDecision::default();
            judge::apply_retrial_selection(state, actor, cards.first().copied(), sink);
        }
        (PendingDecisionKind::RespondDuelSlash { .. }, Action::Pass) => {
            state.pending = PendingDecision::default();
            tricks_single::apply_duel_slash_response(state, actor, None, None, sink);
        }
        (
            PendingDecisionKind::RespondDuelSlash { .. },
            Action::SubmitResponse {
                cards, skill_id, ..
            },
        ) => {
            state.pending = PendingDecision::default();
            tricks_single::apply_duel_slash_response(state, actor, Some(cards), skill_id, sink);
        }
        (PendingDecisionKind::RespondCollateralSlash { .. }, Action::Pass) => {
            state.pending = PendingDecision::default();
            tricks_single::apply_collateral_slash_response(state, actor, None, None, sink);
        }
        (
            PendingDecisionKind::RespondCollateralSlash { .. },
            Action::SubmitResponse {
                cards, skill_id, ..
            },
        ) => {
            state.pending = PendingDecision::default();
            tricks_single::apply_collateral_slash_response(
                state,
                actor,
                Some(cards),
                skill_id,
                sink,
            );
        }
        (PendingDecisionKind::FireAttackShow { .. }, Action::ConfirmCards { cards }) => {
            state.pending = PendingDecision::default();
            tricks_single::apply_fire_attack_show(state, actor, cards[0], sink);
        }
        (PendingDecisionKind::FireAttackDiscard { .. }, Action::Pass) => {
            state.pending = PendingDecision::default();
            tricks_single::apply_fire_attack_discard(state, actor, None);
        }
        (PendingDecisionKind::FireAttackDiscard { .. }, Action::ConfirmCards { cards }) => {
            state.pending = PendingDecision::default();
            tricks_single::apply_fire_attack_discard(state, actor, cards.first().copied());
        }
        (
            PendingDecisionKind::SelectPindianCard { is_initiator, .. },
            Action::ConfirmCards { cards },
        ) => {
            state.pending = PendingDecision::default();
            tricks_single::apply_pindian_card_choice(state, actor, is_initiator, cards[0]);
        }
        (PendingDecisionKind::DiscardPhase { .. }, Action::ConfirmCards { cards }) => {
            state.pending = PendingDecision::default();
            if let Some(top) = state.stack.last_mut()
                && let Frame::Phase(frame) = &mut top.frame
            {
                frame.stage = PhaseStage::Exit;
            }
            let moves: Vec<(CardId, Zone, Option<crate::CardKind>)> = cards
                .into_iter()
                .map(|c| (c, Zone::DiscardPile, None))
                .collect();
            push_move_cards(state, &moves, MoveReason::Discard, Some(actor));
        }
        (PendingDecisionKind::ChooseTriggerSkill { .. }, Action::Pass) => {
            state.pending = PendingDecision::default();
            match state.stack.last().map(|e| &e.frame) {
                Some(Frame::EightDiagram(_)) => {
                    equip::apply_eight_diagram_choice(state, None, sink)
                }
                Some(Frame::Blade(_)) => equip::apply_blade_trigger_choice(state, None, sink),
                Some(Frame::Axe(_)) => equip::apply_axe_trigger_choice(state, None, sink),
                _ => triggers::apply_trigger_choice(state, None, sink),
            }
        }
        (PendingDecisionKind::ChooseTriggerSkill { .. }, Action::TriggerSkill { skill_id }) => {
            state.pending = PendingDecision::default();
            match state.stack.last().map(|e| &e.frame) {
                Some(Frame::EightDiagram(_)) => {
                    equip::apply_eight_diagram_choice(state, Some(skill_id), sink);
                }
                Some(Frame::Blade(_)) => {
                    equip::apply_blade_trigger_choice(state, Some(skill_id), sink);
                }
                Some(Frame::Axe(_)) => {
                    equip::apply_axe_trigger_choice(state, Some(skill_id), sink);
                }
                _ => triggers::apply_trigger_choice(state, Some(skill_id), sink),
            }
        }
        (PendingDecisionKind::BladeSlash { .. }, Action::Pass) => {
            state.pending = PendingDecision::default();
            equip::apply_blade_slash_response(state, None, sink);
        }
        (PendingDecisionKind::BladeSlash { .. }, Action::SubmitResponse { cards, .. }) => {
            state.pending = PendingDecision::default();
            equip::apply_blade_slash_response(state, Some(cards), sink);
        }
        (PendingDecisionKind::AxeDiscard, Action::Pass) => {
            state.pending = PendingDecision::default();
            equip::apply_axe_discard(state, actor, None);
        }
        (PendingDecisionKind::AxeDiscard, Action::ConfirmCards { cards }) => {
            state.pending = PendingDecision::default();
            equip::apply_axe_discard(state, actor, Some(cards));
        }
        (PendingDecisionKind::ChooseZoneCard { target, .. }, Action::PickZoneCard { pick }) => {
            let resolved_card = match pick {
                ZoneCardPick::Hand { slot } => resolve_blind_hand_slot(state, slot),
                ZoneCardPick::Equip { slot } => state.zones.equip(target, slot),
                ZoneCardPick::Judge { index } => state
                    .zones
                    .judge_zone(target)
                    .get(usize::from(index))
                    .map(|jc| jc.card_id),
            };
            state.pending = PendingDecision::default();
            state.pending_blind_map.clear();
            if let Some(top) = state.stack.last_mut()
                && let Frame::ChooseZoneCard(frame) = &mut top.frame
            {
                frame.picked_card = resolved_card;
                frame.stage = ChooseZoneStage::Resolved;
            }
        }
        (PendingDecisionKind::DoubleSwordsChoice, Action::SelectOption { option_index }) => {
            state.pending = PendingDecision::default();
            equip::apply_double_swords_choice(state, option_index, sink);
        }
        (PendingDecisionKind::DoubleSwordsDiscard, Action::ConfirmCards { cards }) => {
            state.pending = PendingDecision::default();
            if let Some(&card_id) = cards.first() {
                equip::apply_double_swords_discard(state, actor, card_id);
            }
        }
        (PendingDecisionKind::ChooseOption { .. }, Action::SelectOption { .. }) => {
            state.pending = PendingDecision::default();
        }
        _ => return Err(ActionError::WrongActionForPrompt),
    }

    debug_assert!(
        state.verify_invariants().is_ok(),
        "invariant violated after apply_action: {:?}",
        state.verify_invariants()
    );

    Ok(())
}
