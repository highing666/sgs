use serde::{Deserialize, Serialize};

use crate::protocol::RespondReason;
use crate::skills::{SkillId, Timing};
use crate::types::{
    CardId, CardKind, DamageElement, GeneralId, MatchResult, MoveReason, Phase, Rank, Role,
    SEAT_COUNT, Seat, Suit, Zone,
};

/// Zero-overhead event sink trait (ADR-0004).
/// Hot paths (ISMCTS / fast simulation) pass `NoopSink`; server, replay, and tests pass `RecordingSink`.
pub trait EventSink {
    /// Compile-time toggle erased via monomorphization (`false` on `NoopSink`).
    /// Callers constructing heap-allocated event payloads (`Vec`/`String`/`format!`)
    /// guard them with `S::ENABLED` / `sink.emit_with(|| ...)` so `NoopSink` incurs zero allocations.
    const ENABLED: bool = true;

    fn emit(&mut self, event: GameEvent);

    #[inline(always)]
    fn emit_with<F: FnOnce() -> GameEvent>(&mut self, f: F) {
        if Self::ENABLED {
            self.emit(f());
        }
    }
}

/// Zero-sized no-op event sink erased at monomorphization time.
#[derive(Copy, Clone, Debug, Default)]
pub struct NoopSink;

impl EventSink for NoopSink {
    const ENABLED: bool = false;

    #[inline(always)]
    fn emit(&mut self, _event: GameEvent) {}
}

/// Recording event sink collecting structured `GameEvent`s for assertions, server frames, and replay.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordingSink {
    events: Vec<GameEvent>,
}

impl RecordingSink {
    pub fn new() -> Self {
        Self { events: Vec::new() }
    }

    pub fn events(&self) -> &[GameEvent] {
        &self.events
    }

    pub fn take_events(&mut self) -> Vec<GameEvent> {
        core::mem::take(&mut self.events)
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }
}

impl EventSink for RecordingSink {
    fn emit(&mut self, event: GameEvent) {
        self.events.push(event);
    }
}

/// Structured domain events emitted by `sgs-core`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum GameEvent {
    GeneralsRevealed {
        generals: [GeneralId; SEAT_COUNT as usize],
        max_hps: [i8; SEAT_COUNT as usize],
    },
    RoundStarted {
        round: u16,
    },
    TurnStarted {
        seat: Seat,
        turn_count: u16,
    },
    TurnSkippedByTurnedOver {
        seat: Seat,
    },
    TurnEnded {
        seat: Seat,
    },
    PhaseStarted {
        seat: Seat,
        phase: Phase,
    },
    PhaseSkipped {
        seat: Seat,
        phase: Phase,
    },
    PhaseEnded {
        seat: Seat,
        phase: Phase,
    },
    CardsMoved {
        cards: Vec<CardId>,
        from: Zone,
        to: Zone,
        reason: MoveReason,
    },
    CardMoveSkipped {
        card_id: CardId,
        expected_from: Zone,
        actual_zone: Zone,
        reason: MoveReason,
    },
    DeckReshuffled {
        card_count: u16,
    },
    DrawSkippedEmptyDeck {
        seat: Seat,
        requested: u8,
        actual: u8,
    },
    SkillTriggered {
        seat: Seat,
        skill_id: SkillId,
        timing: Timing,
    },
    CardUsed {
        seat: Seat,
        kind: CardKind,
        cards: Vec<CardId>,
        targets: Vec<Seat>,
    },
    CardResponded {
        seat: Seat,
        kind: CardKind,
        cards: Vec<CardId>,
    },
    ResponsePassed {
        seat: Seat,
        reason: RespondReason,
        target_seat: Option<Seat>,
        trick_kind: Option<CardKind>,
    },
    CardRecast {
        seat: Seat,
        card_id: CardId,
    },
    CardShown {
        seat: Seat,
        card_id: CardId,
        suit: Suit,
        rank: Rank,
    },
    PindianResult {
        initiator: Seat,
        target: Seat,
        initiator_card: CardId,
        initiator_rank: Rank,
        target_card: CardId,
        target_rank: Rank,
        initiator_won: bool,
    },
    NullifyResolved {
        trick_kind: CardKind,
        target_seat: Option<Seat>,
        depth: u8,
        was_nullified: bool,
    },
    JudgeStarted {
        seat: Seat,
        card_id: CardId,
        suit: Suit,
        rank: Rank,
    },
    JudgeRetried {
        judge_seat: Seat,
        retrier: Seat,
        old_card: CardId,
        new_card: CardId,
        new_suit: Suit,
        new_rank: Rank,
    },
    JudgeResolved {
        seat: Seat,
        card_id: CardId,
        suit: Suit,
        rank: Rank,
    },
    DamageDealt {
        source: Option<Seat>,
        target: Seat,
        amount: u8,
        element: DamageElement,
    },
    HpLost {
        seat: Seat,
        amount: u8,
    },
    HpRecovered {
        seat: Seat,
        amount: u8,
    },
    PlayerChainedChanged {
        seat: Seat,
        chained: bool,
    },
    PlayerTurnedOverChanged {
        seat: Seat,
        turned_over: bool,
    },
    PlayerDied {
        seat: Seat,
        killer: Option<Seat>,
        role: Role,
    },
    CascadeCleanupExecuted {
        frame_label: String,
    },
    MatchFinished {
        result: MatchResult,
    },
}

/// Viewer-scoped, information-isolated domain event safe for client transport and
/// single-seat replay playback (ADR-0002).
///
/// Mirrors `GameEvent` with identical `#[serde(tag = "type")]` JSON discriminant names,
/// except `CardsMoved` and `CardMoveSkipped` redact hidden `CardId`s whenever neither
/// source nor destination `Zone` is visible to the target `ViewerScope`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ViewEvent {
    GeneralsRevealed {
        generals: [GeneralId; SEAT_COUNT as usize],
        max_hps: [i8; SEAT_COUNT as usize],
    },
    RoundStarted {
        round: u16,
    },
    TurnStarted {
        seat: Seat,
        turn_count: u16,
    },
    TurnSkippedByTurnedOver {
        seat: Seat,
    },
    TurnEnded {
        seat: Seat,
    },
    PhaseStarted {
        seat: Seat,
        phase: Phase,
    },
    PhaseSkipped {
        seat: Seat,
        phase: Phase,
    },
    PhaseEnded {
        seat: Seat,
        phase: Phase,
    },
    CardsMoved {
        /// Number of physical cards moved (always visible).
        card_count: u16,
        /// `Some(cards)` iff `from` or `to` is visible to `viewer`; `None` when both are hidden.
        cards: Option<Vec<CardId>>,
        from: Zone,
        to: Zone,
        reason: MoveReason,
    },
    CardMoveSkipped {
        /// `Some(card_id)` iff `expected_from` or `actual_zone` is visible to `viewer`; `None` otherwise.
        card_id: Option<CardId>,
        expected_from: Zone,
        actual_zone: Zone,
        reason: MoveReason,
    },
    DeckReshuffled {
        card_count: u16,
    },
    DrawSkippedEmptyDeck {
        seat: Seat,
        requested: u8,
        actual: u8,
    },
    SkillTriggered {
        seat: Seat,
        skill_id: SkillId,
        timing: Timing,
    },
    CardUsed {
        seat: Seat,
        kind: CardKind,
        cards: Vec<CardId>,
        targets: Vec<Seat>,
    },
    CardResponded {
        seat: Seat,
        kind: CardKind,
        cards: Vec<CardId>,
    },
    ResponsePassed {
        seat: Seat,
        reason: RespondReason,
        target_seat: Option<Seat>,
        trick_kind: Option<CardKind>,
    },
    CardRecast {
        seat: Seat,
        card_id: CardId,
    },
    CardShown {
        seat: Seat,
        card_id: CardId,
        suit: Suit,
        rank: Rank,
    },
    PindianResult {
        initiator: Seat,
        target: Seat,
        initiator_card: CardId,
        initiator_rank: Rank,
        target_card: CardId,
        target_rank: Rank,
        initiator_won: bool,
    },
    NullifyResolved {
        trick_kind: CardKind,
        target_seat: Option<Seat>,
        depth: u8,
        was_nullified: bool,
    },
    JudgeStarted {
        seat: Seat,
        card_id: CardId,
        suit: Suit,
        rank: Rank,
    },
    JudgeRetried {
        judge_seat: Seat,
        retrier: Seat,
        old_card: CardId,
        new_card: CardId,
        new_suit: Suit,
        new_rank: Rank,
    },
    JudgeResolved {
        seat: Seat,
        card_id: CardId,
        suit: Suit,
        rank: Rank,
    },
    DamageDealt {
        source: Option<Seat>,
        target: Seat,
        amount: u8,
        element: DamageElement,
    },
    HpLost {
        seat: Seat,
        amount: u8,
    },
    HpRecovered {
        seat: Seat,
        amount: u8,
    },
    PlayerChainedChanged {
        seat: Seat,
        chained: bool,
    },
    PlayerTurnedOverChanged {
        seat: Seat,
        turned_over: bool,
    },
    PlayerDied {
        seat: Seat,
        killer: Option<Seat>,
        role: Role,
    },
    CascadeCleanupExecuted {
        frame_label: String,
    },
    MatchFinished {
        result: MatchResult,
    },
}
