//! Two-stage secret general drafting (`DraftLord` / `DraftOther`) and 8-player match initialization.

use crate::deck::{GENERALS, general_def};
use crate::events::{EventSink, GameEvent};
use crate::protocol::PromptKind;
use crate::rng::GameRng;
use crate::state::{
    CardZones, DraftFrame, DraftStage, Frame, GameState, MOVE_BATCH_POOL_CAP, MoveBatch,
    PendingDecision, PlayerState, StackEntry, TurnFrame, TurnStage,
};
use crate::types::{
    FixedVec, GENERAL_COUNT, GeneralId, MatchConfig, MatchStatus, MoveReason, Role, SEAT_COUNT,
    Seat, Zone,
};

const LORD_GENERAL_COUNT: usize = 6;
const NON_LORD_GENERAL_COUNT: usize = GENERAL_COUNT - LORD_GENERAL_COUNT;
const REMAINING_AFTER_LORD_COUNT: usize = GENERAL_COUNT - 1;
const STARTING_HAND_SIZE: usize = 4;

/// Construct a deterministic 8-player match in `MatchStatus::Drafting`:
/// - Shuffles non-Lord roles (2 Loyalists, 4 Rebels, 1 Renegade) with Lord fixed and revealed at `Seat(0)`.
/// - Builds the Stage 1 `DraftLord` candidate pool (3 random Lord generals + 2 random non-Lord generals).
/// - Shuffles all 160 physical cards in `DrawPile` (dealt in `Seat Order` once all 8 seats finish drafting).
pub(crate) fn init_new_match(config: MatchConfig, seed: u64) -> GameState {
    let mut rng = GameRng::from_u64_seed(seed);

    let mut other_roles = [
        Role::Loyalist,
        Role::Loyalist,
        Role::Rebel,
        Role::Rebel,
        Role::Rebel,
        Role::Rebel,
        Role::Renegade,
    ];
    rng.shuffle(&mut other_roles);

    let mut players = [PlayerState::default(); SEAT_COUNT as usize];
    players[0] = PlayerState::new_undrafted(Seat::LORD, Role::Lord);
    for i in 1..usize::from(SEAT_COUNT) {
        players[i] = PlayerState::new_undrafted(Seat(i as u8), other_roles[i - 1]);
    }

    let lord_candidates = build_lord_candidates(&mut rng);

    let mut zones = CardZones::new_all_in_draw_pile();
    rng.shuffle(zones.draw_pile.as_mut_slice());

    let mut stack = FixedVec::new();
    stack.push(StackEntry::boundary(Frame::Draft(DraftFrame {
        stage: DraftStage::LordPick,
        lord_candidates,
        lord_general: GeneralId(0),
        other_pools: [[GeneralId(0); 3]; 7],
        picked_mask: 0,
    })));

    GameState {
        match_id: seed,
        config,
        status: MatchStatus::Drafting,
        result: None,
        frame_seq: 0,
        next_prompt_id: 1,
        turn_count: 0,
        round: 1,
        active_turn_seat: Seat::LORD,
        active_phase: None,
        rng,
        players,
        zones,
        stack,
        move_batches: [MoveBatch::default(); MOVE_BATCH_POOL_CAP],
        pending: PendingDecision::default(),
        pending_blind_map: FixedVec::new(),
        draft_picks: [GeneralId(0); SEAT_COUNT as usize],
        general_skills_enabled_mask: 0xFF,
    }
}

fn build_lord_candidates(rng: &mut GameRng) -> [GeneralId; 5] {
    let mut lord_pool = [GeneralId(0); LORD_GENERAL_COUNT];
    let mut other_pool = [GeneralId(0); NON_LORD_GENERAL_COUNT];
    let mut li = 0usize;
    let mut oi = 0usize;
    for g in &GENERALS {
        if g.is_lord_general {
            lord_pool[li] = g.id;
            li += 1;
        } else {
            other_pool[oi] = g.id;
            oi += 1;
        }
    }
    debug_assert_eq!(li, LORD_GENERAL_COUNT);
    debug_assert_eq!(oi, NON_LORD_GENERAL_COUNT);

    rng.shuffle(&mut lord_pool);
    rng.shuffle(&mut other_pool);

    [
        lord_pool[0],
        lord_pool[1],
        lord_pool[2],
        other_pool[0],
        other_pool[1],
    ]
}

fn build_other_pools(rng: &mut GameRng, lord_general: GeneralId) -> [[GeneralId; 3]; 7] {
    let mut remaining = [GeneralId(0); REMAINING_AFTER_LORD_COUNT];
    let mut idx = 0usize;
    for g in &GENERALS {
        if g.id != lord_general {
            remaining[idx] = g.id;
            idx += 1;
        }
    }
    debug_assert_eq!(idx, REMAINING_AFTER_LORD_COUNT);

    rng.shuffle(&mut remaining);

    let mut pools = [[GeneralId(0); 3]; 7];
    for (seat_offset, pool) in pools.iter_mut().enumerate() {
        let base = seat_offset * 3;
        pool[0] = remaining[base];
        pool[1] = remaining[base + 1];
        pool[2] = remaining[base + 2];
    }
    pools
}

/// Build the `PromptKind` owned by the awaiting `DraftFrame`.
pub(crate) fn draft_prompt(frame: &DraftFrame) -> PromptKind {
    match frame.stage {
        DraftStage::LordPick => PromptKind::DraftLord {
            candidates: frame.lord_candidates.to_vec(),
        },
        DraftStage::OthersPick { next_seat } => {
            let pool_idx = usize::from(next_seat - 1);
            PromptKind::DraftOther {
                candidates: frame.other_pools[pool_idx].to_vec(),
                lord_general: frame.lord_general,
            }
        }
    }
}

pub(crate) fn draft_prompt_label(frame: &DraftFrame) -> &'static str {
    match frame.stage {
        DraftStage::LordPick => "DraftLord",
        DraftStage::OthersPick { .. } => "DraftOther",
    }
}

pub(crate) fn draft_candidates(frame: &DraftFrame) -> &[GeneralId] {
    match frame.stage {
        DraftStage::LordPick => &frame.lord_candidates,
        DraftStage::OthersPick { next_seat } => &frame.other_pools[usize::from(next_seat - 1)],
    }
}

/// Advance the top `DraftFrame`. Returns `true` when awaiting a `PickGeneral` decision.
pub(crate) fn step_draft(state: &mut GameState) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::Draft(frame) = top.frame else {
        return false;
    };

    match frame.stage {
        DraftStage::LordPick => {
            state.open_decision(Seat::LORD);
            true
        }
        DraftStage::OthersPick { next_seat } => {
            state.open_decision(Seat(next_seat));
            true
        }
    }
}

/// Apply a validated `Action::PickGeneral` to the active `DraftFrame`.
/// Once the 8th seat (`Seat(7)`) finishes picking, immediately reveals all generals,
/// deals 4 initial hand cards to each seat in `Seat Order`, transitions to `MatchStatus::Playing`,
/// and queues Lord's Turn 1 on the continuation stack.
pub(crate) fn apply_draft_pick<S: EventSink>(
    state: &mut GameState,
    seat: Seat,
    general_id: GeneralId,
    sink: &mut S,
) {
    let def = general_def(general_id);
    let is_lord = seat == Seat::LORD;
    let max_hp = def.max_hp + if is_lord { 1 } else { 0 };

    {
        let p = &mut state.players[seat.index()];
        p.general = general_id;
        p.general_picked = true;
        p.general_revealed = is_lord;
        p.kingdom = def.kingdom;
        p.gender = def.gender;
        p.max_hp = max_hp;
        p.hp = max_hp;
    }
    state.draft_picks[seat.index()] = general_id;

    if is_lord {
        let other_pools = build_other_pools(&mut state.rng, general_id);
        if let Some(top) = state.stack.last_mut()
            && let Frame::Draft(frame) = &mut top.frame
        {
            frame.lord_general = general_id;
            frame.other_pools = other_pools;
            frame.picked_mask |= 1 << seat.0;
            frame.stage = DraftStage::OthersPick { next_seat: 1 };
        }
        return;
    }

    if seat.0 + 1 < SEAT_COUNT {
        if let Some(top) = state.stack.last_mut()
            && let Frame::Draft(frame) = &mut top.frame
        {
            frame.picked_mask |= 1 << seat.0;
            frame.stage = DraftStage::OthersPick {
                next_seat: seat.0 + 1,
            };
        }
    } else {
        finalize_draft(state, sink);
    }
}

fn finalize_draft<S: EventSink>(state: &mut GameState, sink: &mut S) {
    for player in state.players.iter_mut().skip(1) {
        player.general_revealed = true;
    }

    for s in 0..SEAT_COUNT {
        let seat = Seat(s);
        let mut dealt = FixedVec::<crate::types::CardId, STARTING_HAND_SIZE>::new();
        for _ in 0..STARTING_HAND_SIZE {
            if let Some(&top_card) = state.zones.draw_pile.first() {
                state
                    .zones
                    .relocate_card_raw(top_card, Zone::Hand(seat), None);
                dealt.push(top_card);
            }
        }
        if !dealt.is_empty() {
            sink.emit_with(|| GameEvent::CardsMoved {
                cards: dealt.as_slice().to_vec(),
                from: Zone::DrawPile,
                to: Zone::Hand(seat),
                reason: MoveReason::Draw,
            });
        }
    }

    state.status = MatchStatus::Playing;
    state.round = 1;
    state.turn_count = 0;
    state.active_turn_seat = Seat::LORD;
    state.active_phase = None;

    state.stack.pop();
    state
        .stack
        .push(StackEntry::boundary(Frame::Turn(TurnFrame {
            seat: Seat::LORD,
            stage: TurnStage::Start,
            turn_end_triggered: false,
        })));
}
