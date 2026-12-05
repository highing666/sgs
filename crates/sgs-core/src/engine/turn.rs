use crate::engine::judge::push_delayed_trick_resolve;
use crate::engine::movement::push_draw_cards;
use crate::engine::{compute_playable_cards, compute_usable_skills, push_trigger_window};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{PromptKind, SelectCardsReason};
use crate::queries::{countable_hand_size, max_hand_size, next_alive_seat};
use crate::skills::Timing;
use crate::state::{Frame, GameState, PhaseFrame, PhaseStage, StackEntry, TurnFrame, TurnStage};
use crate::types::{CardId, FixedVec, MatchResult, MatchStatus, Phase};

fn phase_start_timing(phase: Phase) -> Timing {
    match phase {
        Phase::Prepare => Timing::PhasePrepareStart,
        Phase::Judge => Timing::PhaseJudgeStart,
        Phase::Draw => Timing::PhaseDrawStart,
        Phase::Play => Timing::PhasePlayStart,
        Phase::Discard => Timing::PhaseDiscardStart,
        Phase::End => Timing::PhaseEndStart,
    }
}

pub(crate) fn reset_turn_scoped_flags(state: &mut GameState, seat: crate::Seat) {
    let p = &mut state.players[seat.index()];
    p.drunk = false;
    p.alcohol_used_in_play = 0;
    p.slash_used_in_play = 0;
    p.skills_sealed_until_turn_end = false;
    p.phase_skill_used_mask = 0;
    p.turn_skill_used_mask = 0;
    p.hand_limit_turn_delta = 0;
    p.exempt_from_hand_limit.clear();
    p.skip_phases_mask = 0;
}

/// Advance the top `TurnFrame` through Start -> 6 Phases -> End -> next alive seat.
pub(crate) fn step_turn<S: EventSink>(state: &mut GameState, sink: &mut S) {
    let Some(top) = state.stack.last_mut() else {
        return;
    };
    let Frame::Turn(frame) = &mut top.frame else {
        return;
    };
    let seat = frame.seat;

    match frame.stage {
        TurnStage::Start => {
            // 200-turn safety valve check at Turn::Start
            if state.turn_count >= state.config.turn_limit {
                state.status = MatchStatus::Finished;
                state.result = Some(MatchResult::DrawByTurnLimit);
                state.active_phase = None;
                state.clear_decision();
                state.pending_blind_map.clear();
                sink.emit(GameEvent::MatchFinished {
                    result: MatchResult::DrawByTurnLimit,
                });
                // Mark entire stack interrupted for clean LIFO unwind
                for entry in state.stack.iter_mut() {
                    entry.interrupted = true;
                }
                return;
            }

            if !state.players[seat.index()].alive {
                frame.stage = TurnStage::End;
                return;
            }

            state.turn_count += 1;
            state.active_turn_seat = seat;
            state.active_phase = None;
            reset_turn_scoped_flags(state, seat);

            // Turned Over check: skip entire turn and flip face-up
            if state.players[seat.index()].turned_over {
                state.players[seat.index()].turned_over = false;
                sink.emit(GameEvent::PlayerTurnedOverChanged {
                    seat,
                    turned_over: false,
                });
                sink.emit(GameEvent::TurnSkippedByTurnedOver { seat });
                if let Some(top) = state.stack.last_mut()
                    && let Frame::Turn(frame) = &mut top.frame
                {
                    frame.stage = TurnStage::End;
                }
                return;
            }

            sink.emit(GameEvent::TurnStarted {
                seat,
                turn_count: state.turn_count,
            });
            if let Some(top) = state.stack.last_mut()
                && let Frame::Turn(frame) = &mut top.frame
            {
                frame.stage = TurnStage::RunPhase(Phase::Prepare);
            }
            push_trigger_window(state, Timing::TurnStart, seat, None);
        }
        TurnStage::RunPhase(phase) => {
            if !state.players[seat.index()].alive {
                frame.stage = TurnStage::End;
                return;
            }
            frame.stage = match phase.next() {
                Some(next_phase) => TurnStage::RunPhase(next_phase),
                None => TurnStage::End,
            };

            if (state.players[seat.index()].skip_phases_mask & phase.bit()) != 0 {
                sink.emit(GameEvent::PhaseSkipped { seat, phase });
                return;
            }

            state
                .stack
                .push(StackEntry::boundary(Frame::Phase(PhaseFrame {
                    seat,
                    phase,
                    stage: PhaseStage::Enter,
                    draw_count: 2,
                    discard_required: 0,
                    judged_cards: FixedVec::new(),
                })));
        }
        TurnStage::End => {
            reset_turn_scoped_flags(state, seat);
            state.active_phase = None;
            sink.emit(GameEvent::TurnEnded { seat });
            state.stack.pop();

            if let Some(next_seat) = next_alive_seat(state, seat) {
                if next_seat.0 <= seat.0 {
                    state.round += 1;
                    sink.emit(GameEvent::RoundStarted { round: state.round });
                }
                state
                    .stack
                    .push(StackEntry::boundary(Frame::Turn(TurnFrame {
                        seat: next_seat,
                        stage: TurnStage::Start,
                    })));
            }
        }
    }
}

/// Advance the top `PhaseFrame`. Returns `true` if awaiting player decision.
pub(crate) fn step_phase<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::Phase(mut frame) = top.frame else {
        return false;
    };
    let seat = frame.seat;
    let phase = frame.phase;
    let draw_count = frame.draw_count;

    match frame.stage {
        PhaseStage::Enter => {
            state.active_phase = Some(phase);
            state.players[seat.index()].phase_skill_used_mask = 0;
            sink.emit(GameEvent::PhaseStarted { seat, phase });
            frame.stage = PhaseStage::Execute;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Phase(frame);
            }
            push_trigger_window(state, phase_start_timing(phase), seat, None);
            false
        }
        PhaseStage::Execute => match phase {
            Phase::Prepare | Phase::End => {
                frame.stage = PhaseStage::Exit;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Phase(frame);
                }
                false
            }
            Phase::Judge => {
                // LIFO (last-in, first-out): find the top-most delayed trick not yet judged this phase.
                let next_trick = if state.players[seat.index()].alive {
                    state
                        .zones
                        .judge_zone(seat)
                        .iter()
                        .rev()
                        .copied()
                        .find(|jc| !frame.judged_cards.contains(&jc.card_id))
                } else {
                    None
                };

                if let Some(jc) = next_trick {
                    let _ = frame.judged_cards.try_push(jc.card_id);
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::Phase(frame);
                    }
                    push_delayed_trick_resolve(state, seat, jc);
                } else {
                    frame.stage = PhaseStage::Exit;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::Phase(frame);
                    }
                }
                false
            }
            Phase::Draw => {
                frame.stage = PhaseStage::Exit;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Phase(frame);
                }
                push_draw_cards(state, seat, draw_count, sink);
                false
            }
            Phase::Play => {
                frame.stage = PhaseStage::AwaitAction;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::Phase(frame);
                }
                state.open_decision(seat);
                true
            }
            Phase::Discard => {
                let countable = countable_hand_size(state, seat);
                let limit = max_hand_size(state, seat);
                if countable > limit {
                    frame.discard_required = (countable - limit) as u8;
                    frame.stage = PhaseStage::AwaitAction;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::Phase(frame);
                    }
                    state.open_decision(seat);
                    true
                } else {
                    frame.stage = PhaseStage::Exit;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::Phase(frame);
                    }
                    false
                }
            }
        },
        PhaseStage::AwaitAction => {
            if !state.pending.is_active() {
                if phase == Phase::Play && state.players[seat.index()].alive {
                    state.open_decision(seat);
                } else {
                    frame.stage = PhaseStage::Exit;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::Phase(frame);
                    }
                    return false;
                }
            }
            true
        }
        PhaseStage::Exit => {
            sink.emit(GameEvent::PhaseEnded { seat, phase });
            state.active_phase = None;
            state.stack.pop();
            false
        }
    }
}

/// Build the `PromptKind` owned by the awaiting `PhaseFrame`.
pub(crate) fn phase_prompt(state: &GameState, frame: &PhaseFrame) -> Option<PromptKind> {
    match frame.phase {
        Phase::Play => Some(PromptKind::PlayPhase {
            playable_cards: compute_playable_cards(state, frame.seat),
            usable_skills: compute_usable_skills(state, frame.seat),
        }),
        Phase::Discard => {
            let required_count = frame.discard_required;
            let exempt = state.players[frame.seat.index()].exempt_from_hand_limit;
            let selectable_cards: Vec<CardId> = state
                .zones
                .hand(frame.seat)
                .iter()
                .copied()
                .filter(|&c| !exempt.contains(c))
                .collect();
            let is_combinatorial = selectable_cards.len() > usize::from(required_count)
                && required_count > 1
                && selectable_cards.len() >= 5;
            Some(PromptKind::SelectCards {
                min_count: required_count,
                max_count: required_count,
                allow_pass: false,
                selectable_cards,
                reason: SelectCardsReason::DiscardPhase,
                is_combinatorial,
            })
        }
        _ => None,
    }
}

pub(crate) fn phase_prompt_label(frame: &PhaseFrame) -> Option<&'static str> {
    match frame.phase {
        Phase::Play => Some("play_phase"),
        Phase::Discard => Some("select_cards"),
        _ => None,
    }
}

#[inline]
pub(crate) fn is_discard_selectable(
    state: &GameState,
    frame: &PhaseFrame,
    card_id: CardId,
) -> bool {
    state.zones.zone_of(card_id) == crate::types::Zone::Hand(frame.seat)
        && !state.players[frame.seat.index()]
            .exempt_from_hand_limit
            .contains(card_id)
}
