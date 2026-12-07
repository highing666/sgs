pub(crate) mod card_play;
pub(crate) mod combat;
pub(crate) mod decision;
pub(crate) mod draft;
pub(crate) mod equip;
pub(crate) mod judge;
pub(crate) mod movement;
pub(crate) mod request_card;
pub(crate) mod skills;
pub(crate) mod subject;
#[cfg(any(test, feature = "test-hooks"))]
pub(crate) mod test_hooks;
pub(crate) mod tricks_multi;
pub(crate) mod tricks_single;
pub(crate) mod triggers;
pub(crate) mod turn;

use crate::events::{EventSink, GameEvent};
use crate::protocol::{Action, ActionError, ChooseZoneReason, Prompt, StepOutcome};
use crate::state::{
    AxeStage, BladeStage, ChooseZoneCardFrame, ChooseZoneStage, DoubleSwordsStage,
    EQUIP_SLOT_ALL_MASK, Frame, GameState, PhaseStage, PindianStage, SingleTrickStage, StackEntry,
};
use crate::types::{
    CardId, CardKind, CardPlay, EquipSlot, EquipSlotMask, MatchResult, MatchStatus, MoveReason,
    Phase, Seat, SpecialPileKind, Zone,
};
use crate::view::{current_prompt, populate_blind_hand_map};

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
    ZonePicked(Option<CardId>),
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
    if matches!(
        state.stack.as_slice()[parent_idx].frame,
        Frame::SkillAction(_)
    ) {
        skills::on_skill_action_return(state, parent_idx, ret, sink);
        return;
    }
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
                request_card::on_request_card_eight_diagram(state, parent_idx, succeeded, sink);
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
            Frame::MultiTrick(_) => {
                tricks_multi::on_multi_trick_card_response(state, parent_idx, response);
            }
            Frame::SingleTrick(_) => {
                tricks_single::on_single_trick_card_response(state, parent_idx, response, sink);
            }
            Frame::Blade(_) => equip::on_blade_card_response(state, parent_idx, response, sink),
            Frame::LordChain(_) => {
                request_card::on_lord_chain_card_response(state, parent_idx, response, sink);
            }
            Frame::RequestCard(_) => {
                request_card::on_request_card_lord_chain(state, parent_idx, response, sink);
            }
            _ => {}
        },
        FrameReturn::Pindian(_) | FrameReturn::ZonePicked(_) => {}
    }
}

#[cfg(feature = "test-hooks")]
pub use self::internal_primitives::{
    ChooseZoneRequest, interrupt_to_boundary, push_choose_zone_card,
};
#[cfg(not(feature = "test-hooks"))]
pub(crate) use self::internal_primitives::{ChooseZoneRequest, push_choose_zone_card};

mod internal_primitives {
    use super::*;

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
    #[cfg(feature = "test-hooks")]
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
                if step_choose_zone_card(state, sink)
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
            Frame::LordChain(_) => {
                if request_card::step_lord_chain(state, sink)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
            Frame::SkillAction(_) => {
                if skills::step_skill_action(state, sink)
                    && let Some(prompt) = current_prompt(state)
                {
                    return StepOutcome::NeedDecision(prompt);
                }
            }
        }
    }
}

fn step_choose_zone_card<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::ChooseZoneCard(mut frame) = top.frame else {
        return false;
    };

    match frame.stage {
        ChooseZoneStage::Prompt => {
            let chooser = frame.chooser;
            let target = frame.target;
            let equip_slot_mask = crate::queries::effective_pickable_equip_mask(
                state,
                chooser,
                target,
                EquipSlotMask::from_bits(frame.equip_slot_mask),
                frame.move_reason,
            );
            let allow_hand = frame.allow_hand && !state.zones.hand(target).is_empty();
            let allow_equip = frame.allow_equip
                && !equip_slot_mask.is_empty()
                && EquipSlot::ALL.iter().any(|&slot| {
                    equip_slot_mask.contains(slot) && state.zones.equip(target, slot).is_some()
                });
            let allow_judge = frame.allow_judge && !state.zones.judge_zone(target).is_empty();

            if !allow_hand && !allow_equip && !allow_judge {
                state.stack.pop();
                deliver_return_to_parent(state, FrameReturn::ZonePicked(None), sink);
                return false;
            }

            // Persist the effective available zones on the frame so prompt & validation stay exact.
            frame.equip_slot_mask = equip_slot_mask.bits();
            frame.allow_hand = allow_hand;
            frame.allow_equip = allow_equip;
            frame.allow_judge = allow_judge;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::ChooseZoneCard(frame);
            }

            if allow_hand {
                populate_blind_hand_map(state, target);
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
            deliver_return_to_parent(state, FrameReturn::ZonePicked(picked), sink);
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
        Frame::Turn(_) => {
            turn::return_all_qianxun_cards_raw(state, sink);
            turn::reset_all_turn_scoped_flags(state);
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
        Frame::LordChain(_) => Some("lord_chain"),
        Frame::SkillAction(f) => {
            skills::cleanup_skill_action(state, f, sink);
            Some("skill_action")
        }
    };
    if let Some(frame_label) = label {
        sink.emit_with(|| GameEvent::CascadeCleanupExecuted {
            frame_label: frame_label.to_owned(),
        });
    }
}

/// Exact rules validation for ANY `Prompt` (including combinatorial windows, ADR-0005).
///
/// Validates strictly against the live `GameState` top continuation frame via the unified
/// `Decision` seam after verifying `MatchStatus`, active decision existence, `prompt.id`,
/// and `prompt.seat`.
pub fn validate_action(
    state: &GameState,
    prompt: &Prompt,
    action: &Action,
) -> Result<(), ActionError> {
    if state.status == MatchStatus::Finished {
        return Err(ActionError::MatchAlreadyFinished);
    }
    if !state.pending.is_active()
        || state.pending.prompt_id != prompt.id
        || state.pending.seat != prompt.seat
    {
        return Err(ActionError::NoActivePrompt);
    }
    decision::validate(state, action).map(|_| ())
}

/// Enumerate legal actions for bounded decision windows (ADR-0005).
/// Combinatorial windows (e.g. large discard combinations) populate a deterministic subset or
/// rely on `validate_action` for arbitrary legal submissions.
pub fn legal_actions(state: &GameState, prompt: &Prompt, out: &mut Vec<Action>) {
    out.clear();
    if state.status == MatchStatus::Finished {
        return;
    }
    if !state.pending.is_active()
        || state.pending.prompt_id != prompt.id
        || state.pending.seat != prompt.seat
    {
        return;
    }
    decision::enumerate_legal(state, out);
}

/// Validate and apply a semantic atomic `Action` directly to the awaiting top continuation `Frame`.
pub fn apply_action<S: EventSink>(
    state: &mut GameState,
    action: Action,
    sink: &mut S,
) -> Result<(), ActionError> {
    let (active_decision, validated_pick) = decision::validate(state, &action)?;

    let actor = state.pending.seat;
    let top_frame = state.stack.last().ok_or(ActionError::NoActivePrompt)?.frame;
    state.frame_seq += 1;
    state.clear_decision();

    if matches!(action, Action::Pass)
        && let Some(event) = active_decision.pass_response_event(state)
    {
        sink.emit(event);
    }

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
                option,
            },
        ) if f.phase == Phase::Play => {
            card_play::apply_play_phase_active_skill(
                state, actor, skill_id, cards, targets, option, sink,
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
        (Frame::ChooseZoneCard(_), Action::PickZoneCard { .. }) => {
            state.pending_blind_map.clear();
            if let Some(top) = state.stack.last_mut()
                && let Frame::ChooseZoneCard(frame) = &mut top.frame
            {
                frame.picked_card = validated_pick.card_id();
                frame.stage = ChooseZoneStage::Resolved;
            }
        }
        (Frame::Dying(_), Action::Pass) => {
            combat::apply_dying_response(state, actor, None, None, sink);
        }
        (
            Frame::Dying(_),
            Action::SubmitResponse {
                cards, skill_id, ..
            },
        ) => {
            combat::apply_dying_response(state, actor, Some(cards), skill_id, sink);
        }
        (Frame::Nullify(_), Action::Pass) => {
            judge::apply_nullify_response(state, actor, None, None, sink);
        }
        (
            Frame::Nullify(_),
            Action::SubmitResponse {
                cards, skill_id, ..
            },
        ) => {
            judge::apply_nullify_response(state, actor, Some(cards), skill_id, sink);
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
        (Frame::LordChain(_), Action::Pass) => {
            request_card::apply_lord_chain_choice(state, None, sink);
        }
        (Frame::LordChain(_), Action::TriggerSkill { skill_id }) => {
            request_card::apply_lord_chain_choice(state, Some(skill_id), sink);
        }
        (Frame::SkillAction(_), action) => {
            skills::apply_skill_action(state, actor, action, validated_pick, sink);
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
