pub(crate) mod card_play;
pub(crate) mod combat;
pub(crate) mod draft;
pub(crate) mod equip;
pub(crate) mod judge;
pub(crate) mod movement;
pub(crate) mod request_card;
pub(crate) mod tricks_multi;
pub(crate) mod tricks_single;
pub(crate) mod triggers;
pub(crate) mod turn;

use crate::deck::card_def;
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, CardView, ChooseZoneReason, JudgeCardView, Prompt, PromptKind,
    RespondKind, StepOutcome, ZoneCardPick,
};
use crate::skills::SkillId;
use crate::state::{
    AxeStage, BladeStage, ChooseZoneCardFrame, ChooseZoneStage, DoubleSwordsStage,
    EQUIP_SLOT_ALL_MASK, Frame, GameState, PhaseStage, PindianStage, SingleTrickStage, StackEntry,
    TriggerStage,
};
use crate::types::{
    CardId, CardKind, CardMask, CardPlay, EquipSlot, GeneralId, HiddenHandSlot, MatchResult,
    MatchStatus, MoveReason, Phase, Seat, SpecialPileKind, Zone,
};
use crate::view::{build_blind_hand_slots, current_prompt, resolve_blind_hand_slot};

/// Canonical slice of all three physical Slash card kinds (shared across prompt construction & validation).
pub(crate) const SLASH_CARD_KINDS: [CardKind; 3] =
    [CardKind::Slash, CardKind::FireSlash, CardKind::ThunderSlash];

pub use equip::{active_armor, active_weapon};
pub use tricks_single::can_pindian;

#[cfg(feature = "test-hooks")]
pub use combat::{push_damage, push_lose_hp, push_slash};
#[cfg(feature = "test-hooks")]
pub use equip::{armor_blocks_slash, armor_blocks_trick, push_eight_diagram, push_respond_slash};
#[cfg(feature = "test-hooks")]
pub use judge::{apply_judge_retrial, push_judge, push_nullify_window};
#[cfg(feature = "test-hooks")]
pub use movement::{push_draw_cards, push_move_cards, reshuffle_discard_into_draw_pile};
#[cfg(feature = "test-hooks")]
pub use tricks_multi::{apply_iron_chain_recast, push_multi_trick};
#[cfg(feature = "test-hooks")]
pub use tricks_single::push_pindian;

#[cfg(not(feature = "test-hooks"))]
#[allow(unused_imports)]
pub(crate) use combat::{push_damage, push_slash};
#[cfg(not(feature = "test-hooks"))]
#[allow(unused_imports)]
pub(crate) use equip::{armor_blocks_slash, armor_blocks_trick, push_eight_diagram};
#[cfg(not(feature = "test-hooks"))]
#[allow(unused_imports)]
pub(crate) use judge::{apply_judge_retrial, push_judge, push_nullify_window};
#[cfg(not(feature = "test-hooks"))]
#[allow(unused_imports)]
pub(crate) use movement::{push_draw_cards, push_move_cards, reshuffle_discard_into_draw_pile};
#[cfg(not(feature = "test-hooks"))]
#[allow(unused_imports)]
pub(crate) use tricks_multi::{apply_iron_chain_recast, push_multi_trick};

pub(crate) use triggers::{push_trigger_window, push_trigger_window_for};

/// Typed return value delivered from a popping child continuation frame strictly to its
/// immediate non-interrupted parent frame (eliminates blind stack scanning & global `last_*` registers).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum FrameReturn {
    Nullify(crate::state::NullifyOutcome),
    Judge(Option<crate::state::JudgeResult>),
    EightDiagram(bool),
    AxeForcedHit,
    Pindian(crate::state::PindianOutcome),
    CardResponse(Option<CardPlay>),
}

/// Deliver `ret` strictly to the immediate non-interrupted parent frame on top of `state.stack`.
pub(crate) fn deliver_return_to_parent<S: EventSink>(
    state: &mut GameState,
    ret: FrameReturn,
    sink: &mut S,
) {
    let Some(parent_idx) = state.stack.iter().rposition(|e| !e.interrupted) else {
        return;
    };
    match ret {
        FrameReturn::Nullify(o) => match &mut state.stack.as_mut_slice()[parent_idx].frame {
            Frame::DelayedTrick(f) => f.nullified = o.was_nullified,
            Frame::MultiTrick(f) => f.current_target_nullified = o.was_nullified,
            Frame::SingleTrick(f) => f.nullified = o.was_nullified,
            _ => {}
        },
        FrameReturn::Judge(r) => match &mut state.stack.as_mut_slice()[parent_idx].frame {
            Frame::DelayedTrick(f) => f.judge_result = r,
            Frame::EightDiagram(f) => f.judge_result = r,
            _ => {}
        },
        FrameReturn::EightDiagram(succeeded) => {
            if matches!(
                state.stack.as_slice()[parent_idx].frame,
                Frame::RequestCard(_)
            ) {
                request_card::on_request_card_eight_diagram(state, succeeded, sink);
            }
        }
        FrameReturn::AxeForcedHit => {
            if let Frame::Slash(slash) = &mut state.stack.as_mut_slice()[parent_idx].frame {
                combat::on_slash_axe_forced_hit(slash);
            }
        }
        FrameReturn::CardResponse(response) => match state.stack.as_slice()[parent_idx].frame {
            Frame::Slash(_) => {
                if let Frame::Slash(slash) = &mut state.stack.as_mut_slice()[parent_idx].frame {
                    combat::on_slash_card_response(slash, response);
                }
            }
            Frame::MultiTrick(_) => tricks_multi::on_multi_trick_card_response(state, response),
            Frame::SingleTrick(_) => {
                tricks_single::on_single_trick_card_response(state, response, sink);
            }
            Frame::Blade(_) => equip::on_blade_card_response(state, response, sink),
            _ => {}
        },
        FrameReturn::Pindian(_) => {}
    }
}
pub(crate) use card_play::{compute_playable_cards, compute_usable_skills};

/// Request parameters for pushing a zero-leakage blind-pick `ChooseZoneCard` continuation frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ChooseZoneRequest {
    pub chooser: Seat,
    pub target: Seat,
    pub allow_hand: bool,
    pub allow_equip: bool,
    pub allow_judge: bool,
    pub equip_slot_mask: u8,
    pub reason: ChooseZoneReason,
    pub destination: Zone,
    pub move_reason: MoveReason,
}

impl ChooseZoneRequest {
    /// Construct a request with `equip_slot_mask = EQUIP_SLOT_ALL_MASK` and `reason = ChooseZoneReason::SkillPick`.
    pub const fn new(
        chooser: Seat,
        target: Seat,
        destination: Zone,
        move_reason: MoveReason,
    ) -> Self {
        Self {
            chooser,
            target,
            allow_hand: false,
            allow_equip: false,
            allow_judge: false,
            equip_slot_mask: EQUIP_SLOT_ALL_MASK,
            reason: ChooseZoneReason::SkillPick,
            destination,
            move_reason,
        }
    }
}

/// Push a zero-leakage blind-pick `ChooseZoneCard` continuation frame onto the stack.
/// Shared primitive for Snatch (#24), Dismantlement (#24), IceSword (#27), KylinBow (#27), etc.
pub fn push_choose_zone_card(state: &mut GameState, req: ChooseZoneRequest) {
    state.stack.push(StackEntry::new(Frame::ChooseZoneCard(
        ChooseZoneCardFrame {
            chooser: req.chooser,
            target: req.target,
            allow_hand: req.allow_hand,
            allow_equip: req.allow_equip,
            allow_judge: req.allow_judge,
            equip_slot_mask: req.equip_slot_mask,
            reason: req.reason,
            destination: req.destination,
            move_reason: req.move_reason,
            stage: ChooseZoneStage::Prompt,
            picked_card: None,
        },
    )));
}

/// Mark frames from stack top down to (and including) the nearest boundary frame as `interrupted`
/// so `step_until_decision` unwinds them strictly LIFO executing each frame's `Cleanup` without panic.
pub fn interrupt_to_boundary(state: &mut GameState) {
    state.clear_decision();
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
            Frame::Slash(_) => combat::step_slash(state, sink),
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
            Frame::RequestCard(_) => {
                if request_card::step_request_card(state, sink)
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

            // Persist the effective available zones on the frame so prompt & validation stay exact.
            frame.allow_hand = allow_hand;
            frame.allow_equip = allow_equip;
            frame.allow_judge = allow_judge;

            if allow_hand {
                let _ = build_blind_hand_slots(state, target);
            } else {
                state.pending_blind_map.clear();
            }

            state.open_decision(chooser);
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

fn choose_zone_card_prompt(state: &GameState, frame: &ChooseZoneCardFrame) -> PromptKind {
    let hand_slots = if frame.allow_hand {
        (0..state.pending_blind_map.len())
            .map(|i| HiddenHandSlot(i as u8))
            .collect()
    } else {
        Vec::new()
    };
    let equips = if frame.allow_equip {
        EquipSlot::ALL
            .iter()
            .filter(|slot| (frame.equip_slot_mask & (1 << slot.index())) != 0)
            .filter_map(|&slot| {
                state
                    .zones
                    .equip(frame.target, slot)
                    .map(CardView::from_card_id)
            })
            .collect()
    } else {
        Vec::new()
    };
    let judge_zone = if frame.allow_judge {
        state
            .zones
            .judge_zone(frame.target)
            .iter()
            .map(|jc| JudgeCardView {
                card: CardView::from_card_id(jc.card_id),
                virtual_as: jc.virtual_as,
            })
            .collect()
    } else {
        Vec::new()
    };
    PromptKind::ChooseZoneCard {
        target: frame.target,
        hand_slots,
        equips,
        judge_zone,
        allow_hand: frame.allow_hand,
        allow_equip: frame.allow_equip,
        allow_judge: frame.allow_judge,
        reason: frame.reason,
    }
}

/// Zero-allocation static prompt label derived directly from the active top continuation `Frame`.
pub(crate) fn active_prompt_label(state: &GameState) -> Option<&'static str> {
    if !state.pending.is_active() {
        return None;
    }
    let top = state.stack.last()?;
    match &top.frame {
        Frame::Draft(f) => Some(draft::draft_prompt_label(f)),
        Frame::Phase(f) => turn::phase_prompt_label(f),
        Frame::TriggerWindow(f) if f.stage == TriggerStage::AwaitChoice => {
            Some("choose_trigger_skill")
        }
        Frame::ChooseZoneCard(_) => Some("choose_zone_card"),
        Frame::Dying(_) | Frame::Nullify(_) | Frame::RequestCard(_) => Some("respond_card"),
        Frame::Retrial(_) | Frame::Pindian(_) => Some("select_cards"),
        Frame::MultiTrick(f) => tricks_multi::multi_trick_prompt_label(f),
        Frame::SingleTrick(f) => tricks_single::single_trick_prompt_label(f),
        Frame::EightDiagram(_) | Frame::Blade(_) => Some("choose_trigger_skill"),
        Frame::DoubleSwords(f) => Some(equip::double_swords_prompt_label(f)),
        Frame::Axe(f) => Some(equip::axe_prompt_label(f)),
        _ => None,
    }
}

/// Build the active `Prompt` DTO directly from the owning top continuation `Frame`.
pub(crate) fn build_active_prompt(state: &GameState) -> Option<Prompt> {
    if !state.pending.is_active() {
        return None;
    }
    let seat = state.pending.seat;
    let top = state.stack.last()?;
    let kind = match &top.frame {
        Frame::Draft(f) => draft::draft_prompt(f),
        Frame::Phase(f) => turn::phase_prompt(state, f)?,
        Frame::TriggerWindow(f) if f.stage == TriggerStage::AwaitChoice => {
            triggers::trigger_window_prompt(state, f)
        }
        Frame::ChooseZoneCard(f) => choose_zone_card_prompt(state, f),
        Frame::Dying(f) => combat::dying_prompt(state, f, seat),
        Frame::Nullify(f) => judge::nullify_prompt(f),
        Frame::Retrial(f) => judge::retrial_prompt(state, f),
        Frame::MultiTrick(f) => tricks_multi::multi_trick_prompt(state, f)?,
        Frame::SingleTrick(f) => tricks_single::single_trick_prompt(state, f)?,
        Frame::Pindian(_) => tricks_single::pindian_prompt(state, seat),
        Frame::RequestCard(f) => request_card::request_card_prompt(f),
        Frame::EightDiagram(_) => equip::eight_diagram_prompt(),
        Frame::DoubleSwords(f) => equip::double_swords_prompt(state, f),
        Frame::Blade(_) => equip::blade_prompt(),
        Frame::Axe(f) => equip::axe_prompt(state, f),
        _ => return None,
    };
    Some(Prompt {
        id: state.pending.prompt_id,
        seat,
        kind,
    })
}

/// Panic-free LIFO `Cleanup` executed when unwinding interrupted frames (ADR-0004).
fn cleanup_frame<S: EventSink>(state: &mut GameState, frame: Frame, sink: &mut S) {
    let label: Option<&'static str> = match frame {
        Frame::Draft(_) => Some("draft"),
        Frame::MoveCards(f) => {
            state.free_move_batch(f.batch_idx);
            Some("move_cards")
        }
        Frame::CleanupBarrier(f) => {
            if f.flush_processing && !state.zones.processing_zone.is_empty() {
                let cards = state.zones.processing_zone;
                for &c in cards.iter() {
                    state.zones.relocate_card_raw(c, Zone::DiscardPile, None);
                }
                sink.emit_with(|| GameEvent::CardsMoved {
                    cards: cards.as_slice().to_vec(),
                    from: Zone::ProcessingZone,
                    to: Zone::DiscardPile,
                    reason: MoveReason::Cleanup,
                });
            }
            if let Some(seat) = f.return_qianxun_seat {
                let mut qx_cards = crate::types::FixedVec::<CardId, { crate::CARD_COUNT }>::new();
                for c in state
                    .zones
                    .special_pile_iter(seat, SpecialPileKind::Qianxun)
                {
                    qx_cards.push(c);
                }
                if !qx_cards.is_empty() {
                    for &c in qx_cards.iter() {
                        state.zones.relocate_card_raw(c, Zone::Hand(seat), None);
                    }
                    sink.emit_with(|| GameEvent::CardsMoved {
                        cards: qx_cards.as_slice().to_vec(),
                        from: Zone::SpecialPile(seat, SpecialPileKind::Qianxun),
                        to: Zone::Hand(seat),
                        reason: MoveReason::Cleanup,
                    });
                }
            }
            sink.emit_with(|| GameEvent::CascadeCleanupExecuted {
                frame_label: format!("barrier_{}", f.label_id),
            });
            None
        }
        Frame::Turn(f) => {
            turn::reset_turn_scoped_flags(state, f.seat);
            state.active_phase = None;
            Some("turn")
        }
        Frame::Phase(_) => {
            state.active_phase = None;
            Some("phase")
        }
        Frame::ChooseZoneCard(_) => {
            state.pending_blind_map.clear();
            Some("choose_zone_card")
        }
        Frame::TriggerWindow(_) => Some("trigger_window"),
        Frame::Slash(f) => {
            combat::cleanup_processing_cards_raw(state, f.card_play.cards.as_slice(), sink);
            Some("slash")
        }
        Frame::BasicEffect(f) => {
            combat::cleanup_processing_cards_raw(state, f.cards.as_slice(), sink);
            Some("basic_effect")
        }
        Frame::Damage(_) => Some("damage"),
        Frame::LoseHp(_) => Some("lose_hp"),
        Frame::Dying(_) => Some("dying"),
        Frame::Death(_) => Some("death"),
        Frame::Nullify(f) => {
            combat::cleanup_processing_cards_raw(state, f.in_flight_cards.as_slice(), sink);
            Some("nullify")
        }
        Frame::Judge(f) => {
            if let Some(c) = f.card_id {
                combat::cleanup_processing_cards_raw(state, &[c], sink);
            }
            Some("judge")
        }
        Frame::Retrial(_) => Some("retrial"),
        Frame::DelayedTrick(f) => {
            combat::cleanup_processing_cards_raw(state, &[f.card_id], sink);
            Some("delayed_trick")
        }
        Frame::EightDiagram(_) => Some("eight_diagram"),
        Frame::MultiTrick(f) => {
            let mut to_flush = crate::types::FixedVec::<CardId, 16>::new();
            for &c in f.amazing_grace_pool.iter() {
                let _ = to_flush.try_push(c);
            }
            for &c in f.card_play.cards.iter() {
                let _ = to_flush.try_push(c);
            }
            combat::cleanup_processing_cards_raw(state, to_flush.as_slice(), sink);
            Some("multi_trick")
        }
        Frame::ChainPropagate(_) => Some("chain_propagate"),
        Frame::SingleTrick(f) => {
            combat::cleanup_processing_cards_raw(state, f.card_play.cards.as_slice(), sink);
            Some("single_trick")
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
            Some("pindian")
        }
        Frame::RequestCard(_) => Some("request_card"),
        Frame::DoubleSwords(_) => Some("double_swords"),
        Frame::Blade(_) => Some("blade"),
        Frame::Axe(_) => Some("axe"),
        Frame::IceSword(_) => Some("ice_sword"),
    };
    if let Some(frame_label) = label {
        sink.emit_with(|| GameEvent::CascadeCleanupExecuted {
            frame_label: frame_label.to_owned(),
        });
    }
}

fn validate_play_phase_action(
    state: &GameState,
    seat: Seat,
    action: &Action,
) -> Result<(), ActionError> {
    match action {
        Action::EndPlayPhase => Ok(()),
        Action::UseCard {
            cards,
            targets,
            as_card,
            recast,
            skill_id,
        } => card_play::validate_play_phase_use_card(
            state, seat, cards, targets, *as_card, *recast, *skill_id,
        ),
        Action::UseActiveSkill {
            skill_id,
            cards,
            targets,
            option,
        } => card_play::validate_play_phase_active_skill(
            state, seat, *skill_id, cards, targets, *option,
        ),
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn validate_select_cards_with(
    action: &Action,
    min_count: u8,
    max_count: u8,
    allow_pass: bool,
    is_selectable: impl Fn(CardId) -> bool,
) -> Result<(), ActionError> {
    match action {
        Action::Pass => {
            if allow_pass {
                Ok(())
            } else {
                Err(ActionError::PassNotAllowed)
            }
        }
        Action::ConfirmCards { cards } => {
            let len = cards.len();
            if len < usize::from(min_count) || len > usize::from(max_count) {
                return Err(ActionError::CardCountOutOfRange {
                    min: min_count,
                    max: max_count,
                    actual: len as u8,
                });
            }
            for (i, &c) in cards.iter().enumerate() {
                if cards[..i].contains(&c) {
                    return Err(ActionError::DuplicateCard(c));
                }
                if !is_selectable(c) {
                    return Err(ActionError::InvalidCardSelection(format!(
                        "card {c:?} is not selectable"
                    )));
                }
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn validate_trigger_skill_with(
    action: &Action,
    has_option: impl Fn(SkillId) -> bool,
) -> Result<(), ActionError> {
    match action {
        Action::Pass => Ok(()),
        Action::TriggerSkill { skill_id } => {
            if has_option(*skill_id) {
                Ok(())
            } else {
                Err(ActionError::InvalidSkillChoice(*skill_id))
            }
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn validate_draft_pick_with(action: &Action, candidates: &[GeneralId]) -> Result<(), ActionError> {
    match action {
        Action::PickGeneral { general_id } if candidates.contains(general_id) => Ok(()),
        Action::PickGeneral { .. } => Err(ActionError::InvalidCardSelection(
            "general not in pool".into(),
        )),
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_respond_card_with(
    state: &GameState,
    seat: Seat,
    action: &Action,
    respond_kind: RespondKind,
    required_cards: &[CardKind],
    min_count: u8,
    max_count: u8,
    allow_pass: bool,
    dying_allow_alcohol: Option<bool>,
) -> Result<(), ActionError> {
    match action {
        Action::Pass if allow_pass => Ok(()),
        Action::Pass => Err(ActionError::PassNotAllowed),
        Action::SubmitResponse {
            cards,
            as_card,
            skill_id,
        } => {
            if let Some(sid) = *skill_id {
                return card_play::validate_response_conversion(
                    state,
                    seat,
                    sid,
                    respond_kind,
                    required_cards,
                    cards,
                    *as_card,
                );
            }
            let len = cards.len();
            if len < usize::from(min_count) || len > usize::from(max_count) {
                return Err(ActionError::CardCountOutOfRange {
                    min: min_count,
                    max: max_count,
                    actual: len as u8,
                });
            }
            for (i, &c) in cards.iter().enumerate() {
                if cards[..i].contains(&c) {
                    return Err(ActionError::DuplicateCard(c));
                }
                if state.zones.zone_of(c) != Zone::Hand(seat) {
                    return Err(ActionError::InvalidCardSelection(format!(
                        "card {c:?} is not in {seat:?}'s hand"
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
            if let Some(allow_alcohol) = dying_allow_alcohol
                && effective_kind == CardKind::Alcohol
                && !allow_alcohol
            {
                return Err(ActionError::InvalidCardSelection(
                    "only the dying seat may use Alcohol".into(),
                ));
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

/// Zero-allocation rules validation directly against the awaiting top continuation `Frame`.
fn validate_active_frame_action(state: &GameState, action: &Action) -> Result<(), ActionError> {
    if state.status == MatchStatus::Finished {
        return Err(ActionError::MatchAlreadyFinished);
    }
    if !state.pending.is_active() {
        return Err(ActionError::NoActivePrompt);
    }
    let seat = state.pending.seat;
    let Some(top) = state.stack.last() else {
        return Err(ActionError::NoActivePrompt);
    };
    match &top.frame {
        Frame::Draft(f) => validate_draft_pick_with(action, draft::draft_candidates(f)),
        Frame::Phase(f) => match f.phase {
            Phase::Play => validate_play_phase_action(state, seat, action),
            Phase::Discard => validate_select_cards_with(
                action,
                f.discard_required,
                f.discard_required,
                false,
                |c| turn::is_discard_selectable(state, f, c),
            ),
            _ => Err(ActionError::NoActivePrompt),
        },
        Frame::TriggerWindow(f) if f.stage == TriggerStage::AwaitChoice => {
            validate_trigger_skill_with(action, |sid| {
                triggers::trigger_window_has_option(state, f, sid)
            })
        }
        Frame::ChooseZoneCard(f) => match action {
            Action::PickZoneCard { pick } => match pick {
                ZoneCardPick::Hand { slot } => {
                    if !f.allow_hand {
                        return Err(ActionError::InvalidZonePick("hand pick not allowed".into()));
                    }
                    if resolve_blind_hand_slot(state, *slot).is_none() {
                        return Err(ActionError::InvalidZonePick(format!(
                            "invalid hidden hand slot {slot:?}"
                        )));
                    }
                    Ok(())
                }
                ZoneCardPick::Equip { slot } => {
                    if !f.allow_equip {
                        return Err(ActionError::InvalidZonePick(
                            "equip pick not allowed".into(),
                        ));
                    }
                    if state.zones.equip(f.target, *slot).is_none() {
                        return Err(ActionError::InvalidZonePick(format!(
                            "equip slot {slot:?} is empty"
                        )));
                    }
                    if (f.equip_slot_mask & (1 << slot.index())) == 0 {
                        return Err(ActionError::InvalidZonePick(format!(
                            "equip slot {slot:?} is not eligible for this pick"
                        )));
                    }
                    Ok(())
                }
                ZoneCardPick::Judge { index } => {
                    if !f.allow_judge {
                        return Err(ActionError::InvalidZonePick(
                            "judge pick not allowed".into(),
                        ));
                    }
                    if usize::from(*index) >= state.zones.judge_zone(f.target).len() {
                        return Err(ActionError::InvalidZonePick(format!(
                            "judge index {index} out of bounds"
                        )));
                    }
                    Ok(())
                }
            },
            _ => Err(ActionError::WrongActionForPrompt),
        },
        Frame::Dying(f) => {
            let allow_alcohol = seat == f.dying_seat;
            let required: &[CardKind] = if allow_alcohol {
                &[CardKind::Peach, CardKind::Alcohol]
            } else {
                &[CardKind::Peach]
            };
            validate_respond_card_with(
                state,
                seat,
                action,
                RespondKind::Use,
                required,
                1,
                1,
                true,
                Some(allow_alcohol),
            )
        }
        Frame::Nullify(_) => validate_respond_card_with(
            state,
            seat,
            action,
            RespondKind::Use,
            &[CardKind::Nullification],
            1,
            1,
            true,
            None,
        ),
        Frame::Retrial(f) => validate_select_cards_with(action, 1, 1, true, |c| {
            judge::is_retrial_card_eligible(state, f, c)
        }),
        Frame::MultiTrick(f) if f.card_play.kind == CardKind::AmazingGrace => {
            validate_select_cards_with(action, 1, 1, false, |c| {
                tricks_multi::is_amazing_grace_card_selectable(state, f, c)
            })
        }
        Frame::SingleTrick(f) => match f.stage {
            SingleTrickStage::FireAttackAwaitShow => {
                validate_select_cards_with(action, 1, 1, false, |c| {
                    state.zones.zone_of(c) == Zone::Hand(f.target)
                })
            }
            SingleTrickStage::FireAttackAwaitDiscard { shown_suit } => {
                validate_select_cards_with(action, 1, 1, true, |c| {
                    state.zones.zone_of(c) == Zone::Hand(f.user) && card_def(c).suit == shown_suit
                })
            }
            _ => Err(ActionError::NoActivePrompt),
        },
        Frame::Pindian(_) => validate_select_cards_with(action, 1, 1, false, |c| {
            state.zones.zone_of(c) == Zone::Hand(seat)
        }),
        Frame::RequestCard(f) => validate_respond_card_with(
            state,
            seat,
            action,
            f.respond_kind,
            request_card::required_cards_slice(f.card_kind),
            1,
            1,
            true,
            None,
        ),
        Frame::EightDiagram(_) => {
            validate_trigger_skill_with(action, |sid| sid == SkillId::EightDiagram)
        }
        Frame::DoubleSwords(f) => match f.stage {
            DoubleSwordsStage::ChooseOption => match action {
                Action::SelectOption { option_index } if *option_index < 2 => Ok(()),
                Action::SelectOption { option_index } => {
                    Err(ActionError::InvalidOptionIndex(*option_index))
                }
                _ => Err(ActionError::WrongActionForPrompt),
            },
            DoubleSwordsStage::SelectDiscard => {
                validate_select_cards_with(action, 1, 1, false, |c| {
                    state.zones.zone_of(c) == Zone::Hand(f.target)
                })
            }
        },
        Frame::Blade(f) if f.stage == BladeStage::AskTrigger => {
            validate_trigger_skill_with(action, |sid| sid == SkillId::Blade)
        }
        Frame::Axe(f) => match f.stage {
            AxeStage::AskTrigger => validate_trigger_skill_with(action, |sid| sid == SkillId::Axe),
            AxeStage::SelectDiscard => validate_select_cards_with(action, 2, 2, true, |c| {
                equip::is_axe_card_eligible(state, f.user, c)
            }),
        },
        _ => Err(ActionError::NoActivePrompt),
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
        PromptKind::PlayPhase { .. } => validate_play_phase_action(state, prompt.seat, action),
        PromptKind::SelectCards {
            min_count,
            max_count,
            allow_pass,
            selectable_cards,
            ..
        } => validate_select_cards_with(action, *min_count, *max_count, *allow_pass, |c| {
            selectable_cards.contains(&c)
        }),
        PromptKind::ChooseTriggerSkill { options, .. } => {
            validate_trigger_skill_with(action, |sid| options.iter().any(|o| o.skill_id == sid))
        }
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
            validate_draft_pick_with(action, candidates)
        }
        PromptKind::RespondCard {
            respond_kind,
            required_cards,
            min_count,
            max_count,
            allow_pass,
            dying_ctx,
            ..
        } => validate_respond_card_with(
            state,
            prompt.seat,
            action,
            *respond_kind,
            required_cards,
            *min_count,
            *max_count,
            *allow_pass,
            dying_ctx.as_ref().map(|d| d.allow_alcohol),
        ),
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
                let mut seen = CardMask::EMPTY;
                for &c in top.iter().chain(bottom.iter()) {
                    if seen.contains(c) {
                        return Err(ActionError::DuplicateCard(c));
                    }
                    if !cards.iter().any(|cv| cv.id == c) {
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
        PromptKind::DistributeCards {
            cards,
            eligible_targets,
            max_targets,
            min_assign,
            max_assign,
        } => match action {
            Action::SubmitDistribution { assignments } => {
                let len = assignments.len();
                if len < usize::from(*min_assign) || len > usize::from(*max_assign) {
                    return Err(ActionError::CardCountOutOfRange {
                        min: *min_assign,
                        max: *max_assign,
                        actual: len as u8,
                    });
                }
                let mut seen_cards = CardMask::EMPTY;
                let mut distinct_targets_mask: u8 = 0;
                for assignment in assignments {
                    if seen_cards.contains(assignment.card_id) {
                        return Err(ActionError::DuplicateCard(assignment.card_id));
                    }
                    let card_valid = if cards.is_empty() {
                        state.zones.zone_of(assignment.card_id) == Zone::Hand(prompt.seat)
                    } else {
                        cards.iter().any(|cv| cv.id == assignment.card_id)
                    };
                    if !card_valid {
                        return Err(ActionError::InvalidCardSelection(format!(
                            "card {:?} is not eligible for distribution",
                            assignment.card_id
                        )));
                    }
                    seen_cards.insert(assignment.card_id);
                    if !eligible_targets.contains(&assignment.target)
                        || !state.players[assignment.target.index()].alive
                    {
                        return Err(ActionError::InvalidTargetSelection(format!(
                            "{:?} is not an eligible alive distribution target",
                            assignment.target
                        )));
                    }
                    distinct_targets_mask |= 1u8 << assignment.target.0;
                }
                if *max_targets > 0 && distinct_targets_mask.count_ones() > u32::from(*max_targets)
                {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "assigned to {} distinct targets, max allowed is {max_targets}",
                        distinct_targets_mask.count_ones()
                    )));
                }
                Ok(())
            }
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
            card_play::enumerate_play_phase_conversions(state, prompt.seat, usable_skills, out);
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
            card_play::enumerate_response_conversions(
                state,
                prompt.seat,
                *respond_kind,
                required_cards,
                out,
            );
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
        PromptKind::DistributeCards {
            cards,
            eligible_targets,
            min_assign,
            ..
        } => {
            if *min_assign == 0 {
                out.push(Action::SubmitDistribution {
                    assignments: Vec::new(),
                });
            } else if let Some(&target) = eligible_targets
                .iter()
                .find(|&&t| state.players[t.index()].alive)
            {
                let pool: Vec<CardId> = if cards.is_empty() {
                    state.zones.hand(prompt.seat).to_vec()
                } else {
                    cards.iter().map(|c| c.id).collect()
                };
                if pool.len() >= usize::from(*min_assign) {
                    out.push(Action::SubmitDistribution {
                        assignments: pool[..usize::from(*min_assign)]
                            .iter()
                            .map(|&card_id| crate::protocol::CardAssignment { card_id, target })
                            .collect(),
                    });
                }
            }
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

/// Validate and apply a semantic atomic `Action` directly to the awaiting top continuation `Frame`.
pub fn apply_action<S: EventSink>(
    state: &mut GameState,
    action: Action,
    sink: &mut S,
) -> Result<(), ActionError> {
    validate_active_frame_action(state, &action)?;

    let actor = state.pending.seat;
    let top_frame = state.stack.last().ok_or(ActionError::NoActivePrompt)?.frame;
    state.frame_seq += 1;
    state.clear_decision();

    match (top_frame, action) {
        (Frame::Draft(_), Action::PickGeneral { general_id }) => {
            draft::apply_draft_pick(state, actor, general_id, sink);
        }
        (Frame::Phase(f), Action::EndPlayPhase) if f.phase == Phase::Play => {
            if let Some(top) = state.stack.last_mut()
                && let Frame::Phase(frame) = &mut top.frame
            {
                frame.stage = PhaseStage::Exit;
            }
        }
        (
            Frame::Phase(f),
            Action::UseCard {
                cards,
                targets,
                recast,
                skill_id,
                ..
            },
        ) if f.phase == Phase::Play => {
            card_play::apply_play_phase_use_card(
                state, actor, cards, targets, recast, skill_id, sink,
            );
        }
        (
            Frame::Phase(f),
            Action::UseActiveSkill {
                skill_id,
                cards,
                targets,
                ..
            },
        ) if f.phase == Phase::Play => {
            card_play::apply_play_phase_use_card(
                state,
                actor,
                cards,
                targets,
                false,
                Some(skill_id),
                sink,
            );
        }
        (Frame::Phase(f), Action::ConfirmCards { cards }) if f.phase == Phase::Discard => {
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
        (Frame::TriggerWindow(_), Action::Pass) => {
            triggers::apply_trigger_choice(state, None, sink);
        }
        (Frame::TriggerWindow(_), Action::TriggerSkill { skill_id }) => {
            triggers::apply_trigger_choice(state, Some(skill_id), sink);
        }
        (Frame::ChooseZoneCard(f), Action::PickZoneCard { pick }) => {
            let resolved_card = match pick {
                ZoneCardPick::Hand { slot } => resolve_blind_hand_slot(state, slot),
                ZoneCardPick::Equip { slot } => state.zones.equip(f.target, slot),
                ZoneCardPick::Judge { index } => state
                    .zones
                    .judge_zone(f.target)
                    .get(usize::from(index))
                    .map(|jc| jc.card_id),
            };
            state.pending_blind_map.clear();
            if let Some(top) = state.stack.last_mut()
                && let Frame::ChooseZoneCard(frame) = &mut top.frame
            {
                frame.picked_card = resolved_card;
                frame.stage = ChooseZoneStage::Resolved;
            }
        }
        (Frame::Dying(_), Action::Pass) => {
            combat::apply_dying_response(state, actor, None, sink);
        }
        (Frame::Dying(_), Action::SubmitResponse { cards, .. }) => {
            combat::apply_dying_response(state, actor, Some(cards), sink);
        }
        (Frame::Nullify(_), Action::Pass) => {
            judge::apply_nullify_response(state, actor, None, sink);
        }
        (Frame::Nullify(_), Action::SubmitResponse { cards, .. }) => {
            judge::apply_nullify_response(state, actor, Some(cards), sink);
        }
        (Frame::Retrial(_), Action::Pass) => {
            judge::apply_retrial_selection(state, actor, None, sink);
        }
        (Frame::Retrial(_), Action::ConfirmCards { cards }) => {
            judge::apply_retrial_selection(state, actor, cards.first().copied(), sink);
        }
        (Frame::MultiTrick(f), Action::ConfirmCards { cards })
            if f.card_play.kind == CardKind::AmazingGrace =>
        {
            if let Some(&chosen) = cards.first() {
                tricks_multi::apply_amazing_grace_pick(state, actor, chosen);
            }
        }
        (Frame::SingleTrick(f), Action::Pass) => match f.stage {
            SingleTrickStage::FireAttackAwaitDiscard { .. } => {
                tricks_single::apply_fire_attack_discard(state, actor, None);
            }
            _ => return Err(ActionError::WrongActionForPrompt),
        },
        (Frame::SingleTrick(f), Action::ConfirmCards { cards }) => match f.stage {
            SingleTrickStage::FireAttackAwaitShow => {
                tricks_single::apply_fire_attack_show(state, actor, cards[0], sink);
            }
            SingleTrickStage::FireAttackAwaitDiscard { .. } => {
                tricks_single::apply_fire_attack_discard(state, actor, cards.first().copied());
            }
            _ => return Err(ActionError::WrongActionForPrompt),
        },
        (Frame::Pindian(f), Action::ConfirmCards { cards }) => {
            let is_initiator = f.stage == PindianStage::PickInitiator;
            tricks_single::apply_pindian_card_choice(state, actor, is_initiator, cards[0]);
        }
        (Frame::RequestCard(_), Action::Pass) => {
            request_card::apply_request_card(state, actor, None, None, sink);
        }
        (
            Frame::RequestCard(_),
            Action::SubmitResponse {
                cards, skill_id, ..
            },
        ) => {
            request_card::apply_request_card(state, actor, Some(cards), skill_id, sink);
        }
        (Frame::EightDiagram(_), Action::Pass) => {
            equip::apply_eight_diagram_choice(state, None, sink);
        }
        (Frame::EightDiagram(_), Action::TriggerSkill { skill_id }) => {
            equip::apply_eight_diagram_choice(state, Some(skill_id), sink);
        }
        (Frame::DoubleSwords(f), Action::SelectOption { option_index })
            if f.stage == DoubleSwordsStage::ChooseOption =>
        {
            equip::apply_double_swords_choice(state, option_index, sink);
        }
        (Frame::DoubleSwords(f), Action::ConfirmCards { cards })
            if f.stage == DoubleSwordsStage::SelectDiscard =>
        {
            if let Some(&card_id) = cards.first() {
                equip::apply_double_swords_discard(state, actor, card_id);
            }
        }
        (Frame::Blade(f), Action::Pass) if f.stage == BladeStage::AskTrigger => {
            equip::apply_blade_trigger_choice(state, None, sink);
        }
        (Frame::Blade(f), Action::TriggerSkill { skill_id })
            if f.stage == BladeStage::AskTrigger =>
        {
            equip::apply_blade_trigger_choice(state, Some(skill_id), sink);
        }
        (Frame::Axe(f), Action::Pass) => match f.stage {
            AxeStage::AskTrigger => equip::apply_axe_trigger_choice(state, None, sink),
            AxeStage::SelectDiscard => equip::apply_axe_discard(state, actor, None, sink),
        },
        (Frame::Axe(f), Action::TriggerSkill { skill_id }) if f.stage == AxeStage::AskTrigger => {
            equip::apply_axe_trigger_choice(state, Some(skill_id), sink);
        }
        (Frame::Axe(f), Action::ConfirmCards { cards }) if f.stage == AxeStage::SelectDiscard => {
            equip::apply_axe_discard(state, actor, Some(cards), sink);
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
