use crate::GameRng;
use crate::deck::{card_def, general_def};
use crate::engine::{apply_action, step_until_decision};
use crate::events::{GameEvent, RecordingSink};
use crate::protocol::{Action, ActionError, Prompt, StepOutcome};
use crate::skills::SkillId;
use crate::state::{
    CardZones, Frame, GameState, MoveBatch, PendingDecision, PlayerState, StackEntry, TurnFrame,
    TurnStage,
};
use crate::types::{
    CARD_COUNT, CardId, CardKind, FixedVec, Gender, GeneralId, MatchConfig, MatchStatus, Phase,
    Rank, Role, SEAT_COUNT, Seat, SpecialPileKind, Suit, Zone,
};
use crate::view::verify_zero_leakage;

/// Semantic card selector for extracting a unique physical card from the real 160-card deck.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CardSpec {
    pub kind: CardKind,
    pub suit: Option<Suit>,
    pub rank: Option<Rank>,
}

impl CardSpec {
    pub const fn kind(kind: CardKind) -> Self {
        Self {
            kind,
            suit: None,
            rank: None,
        }
    }

    pub const fn with_suit(kind: CardKind, suit: Suit) -> Self {
        Self {
            kind,
            suit: Some(suit),
            rank: None,
        }
    }

    pub const fn exact(kind: CardKind, suit: Suit, rank: Rank) -> Self {
        Self {
            kind,
            suit: Some(suit),
            rank: Some(rank),
        }
    }

    fn matches(self, id: CardId) -> bool {
        let def = card_def(id);
        def.kind == self.kind
            && self.suit.is_none_or(|s| def.suit == s)
            && self.rank.is_none_or(|r| def.rank == r)
    }
}

impl From<CardKind> for CardSpec {
    fn from(kind: CardKind) -> Self {
        Self::kind(kind)
    }
}

impl From<(CardKind, Suit)> for CardSpec {
    fn from((kind, suit): (CardKind, Suit)) -> Self {
        Self::with_suit(kind, suit)
    }
}

impl From<(CardKind, Suit, Rank)> for CardSpec {
    fn from((kind, suit, rank): (CardKind, Suit, Rank)) -> Self {
        Self::exact(kind, suit, rank)
    }
}

/// Strongly typed fluent builder for Golden Scenarios, tactical puzzles, and debugging.
/// Always draws unique physical cards from the real 160-card OL Classic Junzheng pool
/// and enforces valid 8-seat topology.
pub struct ScenarioBuilder {
    state: GameState,
    allocated: [bool; CARD_COUNT],
    start_seat: Seat,
    start_phase: Option<Phase>,
    pinned_top: Vec<CardId>,
    tail_move: Option<(usize, Seat)>,
}

impl ScenarioBuilder {
    pub fn new(seed: u64) -> Self {
        let mut rng = GameRng::from_u64_seed(seed);
        let default_roles = [
            Role::Lord,
            Role::Loyalist,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ];
        let mut players = [PlayerState::default(); SEAT_COUNT as usize];
        for s in 0..usize::from(SEAT_COUNT) {
            players[s] = PlayerState::new(Seat(s as u8), default_roles[s], GeneralId(s as u8));
        }

        let mut zones = CardZones::new_all_in_draw_pile();
        rng.shuffle(zones.draw_pile.as_mut_slice());

        let state = GameState {
            match_id: seed,
            config: MatchConfig::standard_eight_player(),
            status: MatchStatus::Playing,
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
            stack: FixedVec::new(),
            move_batches: [MoveBatch::default(); crate::MOVE_BATCH_POOL_CAP],
            pending: PendingDecision::default(),
            pending_blind_map: FixedVec::new(),
            draft_picks: core::array::from_fn(|i| GeneralId(i as u8)),
            general_skills_enabled_mask: 0x00,
        };

        Self {
            state,
            allocated: [false; CARD_COUNT],
            start_seat: Seat::LORD,
            start_phase: Some(Phase::Play),
            pinned_top: Vec::new(),
            tail_move: None,
        }
    }

    fn take_unique_card(&mut self, spec: CardSpec) -> CardId {
        for &id in self.state.zones.draw_pile.iter() {
            if !self.allocated[id.index()] && spec.matches(id) {
                self.allocated[id.index()] = true;
                return id;
            }
        }
        panic!("ScenarioBuilder: no remaining unallocated card matching {spec:?} in 160-card pool");
    }

    pub fn match_id(mut self, id: u64) -> Self {
        self.state.match_id = id;
        self
    }

    pub fn turn_limit(mut self, limit: u16) -> Self {
        self.state.config.turn_limit = limit;
        self
    }

    pub fn turn_count(mut self, count: u16) -> Self {
        self.state.turn_count = count;
        self
    }

    pub fn seat_role(mut self, seat: Seat, role: Role) -> Self {
        self.state.players[seat.index()].role = role;
        self.state.players[seat.index()].role_revealed =
            role == Role::Lord || !self.state.players[seat.index()].alive;
        self
    }

    pub fn seat_general(mut self, seat: Seat, general: GeneralId) -> Self {
        let def = general_def(general);
        let p = &mut self.state.players[seat.index()];
        p.general = general;
        p.general_picked = true;
        p.general_revealed = true;
        p.kingdom = def.kingdom;
        p.gender = def.gender;
        let bonus = if p.role == Role::Lord { 1 } else { 0 };
        p.max_hp = def.max_hp + bonus;
        p.hp = p.max_hp;
        self.state.draft_picks[seat.index()] = general;
        self.state.general_skills_enabled_mask |= 1u8 << seat.0;
        self
    }

    /// Enable real general skills for all 8 seats in this scenario.
    pub fn enable_all_general_skills(mut self) -> Self {
        self.state.general_skills_enabled_mask = 0xFF;
        self
    }

    /// Explicitly disable general skills for a single `seat` (keeps metadata & HP intact).
    pub fn disable_general_skills(mut self, seat: Seat) -> Self {
        self.state.general_skills_enabled_mask &= !(1u8 << seat.0);
        self
    }

    pub fn seat_gender(mut self, seat: Seat, gender: Gender) -> Self {
        self.state.players[seat.index()].gender = gender;
        self
    }

    pub fn seat_hp(mut self, seat: Seat, hp: i8, max_hp: i8) -> Self {
        let p = &mut self.state.players[seat.index()];
        p.hp = hp;
        p.max_hp = max_hp;
        self
    }

    pub fn seat_dead(mut self, seat: Seat) -> Self {
        let p = &mut self.state.players[seat.index()];
        p.alive = false;
        p.hp = 0;
        p.role_revealed = true;
        self
    }

    pub fn seat_chained(mut self, seat: Seat) -> Self {
        self.state.players[seat.index()].chained = true;
        self
    }

    pub fn seat_turned_over(mut self, seat: Seat) -> Self {
        self.state.players[seat.index()].turned_over = true;
        self
    }

    pub fn seat_drunk(mut self, seat: Seat) -> Self {
        self.state.players[seat.index()].drunk = true;
        self
    }

    pub fn seat_skills_sealed(mut self, seat: Seat) -> Self {
        self.state.players[seat.index()].skills_sealed_until_turn_end = true;
        self
    }

    pub fn seat_extra_skill(mut self, seat: Seat, skill_id: SkillId) -> Self {
        self.state.players[seat.index()].extra_skills.push(skill_id);
        self
    }

    pub fn seat_hand(mut self, seat: Seat, specs: &[CardSpec]) -> Self {
        for &spec in specs {
            let id = self.take_unique_card(spec);
            self.state.force_place_card_for_setup(id, Zone::Hand(seat));
        }
        self
    }

    pub fn seat_equip(mut self, seat: Seat, spec: CardSpec) -> Self {
        let id = self.take_unique_card(spec);
        let slot = card_def(id)
            .kind
            .equip_slot()
            .expect("ScenarioBuilder::seat_equip requires an equipment card");
        self.state
            .force_place_card_for_setup(id, Zone::EquipmentZone(seat, slot));
        self
    }

    pub fn seat_judge(mut self, seat: Seat, spec: CardSpec, virtual_as: Option<CardKind>) -> Self {
        let id = self.take_unique_card(spec);
        let logical = virtual_as.unwrap_or_else(|| card_def(id).kind);
        self.state
            .force_place_judge_card_for_setup(id, seat, logical);
        self
    }

    pub fn seat_special_pile(
        mut self,
        seat: Seat,
        kind: SpecialPileKind,
        specs: &[CardSpec],
    ) -> Self {
        for &spec in specs {
            let id = self.take_unique_card(spec);
            self.state
                .force_place_card_for_setup(id, Zone::SpecialPile(seat, kind));
        }
        self
    }

    pub fn discard_pile(mut self, specs: &[CardSpec]) -> Self {
        for &spec in specs {
            let id = self.take_unique_card(spec);
            self.state.force_place_card_for_setup(id, Zone::DiscardPile);
        }
        self
    }

    /// Pin exact cards at the TOP of `DrawPile` (`specs[0]` is drawn first).
    pub fn draw_pile_top(mut self, specs: &[CardSpec]) -> Self {
        for &spec in specs {
            let id = self.take_unique_card(spec);
            self.pinned_top.push(id);
        }
        self
    }

    /// Keep only `keep_top` cards in `DrawPile`, relocating the remaining tail cards to `sink_seat`'s `Hand`.
    /// Useful for constructing reshuffle and double-empty draw edge cases while preserving 160-card conservation.
    pub fn move_draw_pile_tail_to_hand(mut self, keep_top: usize, sink_seat: Seat) -> Self {
        self.tail_move = Some((keep_top, sink_seat));
        self
    }

    /// Jump directly into `(seat, phase)` inside `seat`'s turn.
    pub fn start_at(mut self, seat: Seat, phase: Phase) -> Self {
        self.start_seat = seat;
        self.start_phase = Some(phase);
        self
    }

    /// Start at the beginning of `seat`'s turn (`TurnStage::Start`, runs safety valve & `Turned Over`).
    pub fn start_turn_at(mut self, seat: Seat) -> Self {
        self.start_seat = seat;
        self.start_phase = None;
        self
    }

    pub fn build(mut self) -> ScenarioRunner {
        if !self.pinned_top.is_empty() {
            self.state.pin_draw_pile_top_for_setup(&self.pinned_top);
        }
        if let Some((keep_top, sink_seat)) = self.tail_move {
            let tail: Vec<CardId> = self
                .state
                .zones
                .draw_pile
                .as_slice()
                .iter()
                .skip(keep_top)
                .copied()
                .collect();
            for c in tail {
                self.state
                    .force_place_card_for_setup(c, Zone::Hand(sink_seat));
            }
        }

        self.state.active_turn_seat = self.start_seat;
        self.state.stack.clear();
        let stage = match self.start_phase {
            Some(phase) => {
                if self.state.turn_count == 0 {
                    self.state.turn_count = 1;
                }
                TurnStage::RunPhase(phase)
            }
            None => TurnStage::Start,
        };
        self.state
            .stack
            .push(StackEntry::boundary(Frame::Turn(TurnFrame {
                seat: self.start_seat,
                stage,
                turn_end_triggered: false,
            })));

        let runner = ScenarioRunner {
            state: self.state,
            sink: RecordingSink::new(),
        };
        runner.assert_invariants();
        runner
    }
}

/// Deterministic test harness driving `sgs-core` through its public synchronous seam
/// and automatically verifying 160-card conservation, stack validity, and 8-seat zero-leakage
/// after EVERY step and EVERY `apply_action`.
pub struct ScenarioRunner {
    state: GameState,
    sink: RecordingSink,
}

impl ScenarioRunner {
    pub fn state(&self) -> &GameState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut GameState {
        &mut self.state
    }

    pub fn events(&self) -> &[GameEvent] {
        self.sink.events()
    }

    pub fn take_events(&mut self) -> Vec<GameEvent> {
        self.sink.take_events()
    }

    pub fn assert_invariants(&self) {
        self.state
            .verify_invariants()
            .expect("ScenarioRunner global state invariant violated");
        verify_zero_leakage(&self.state)
            .expect("ScenarioRunner 8-seat PlayerView zero-leakage invariant violated");
    }

    pub fn step(&mut self) -> StepOutcome {
        let outcome = step_until_decision(&mut self.state, &mut self.sink);
        self.assert_invariants();
        outcome
    }

    pub fn expect_prompt(&mut self, expected_seat: Seat) -> Prompt {
        match self.step() {
            StepOutcome::NeedDecision(prompt) => {
                assert_eq!(
                    prompt.seat, expected_seat,
                    "expected prompt for {expected_seat:?}, got prompt for {:?}: {:?}",
                    prompt.seat, prompt.kind
                );
                prompt
            }
            StepOutcome::Finished(result) => {
                panic!("expected prompt for {expected_seat:?}, but match finished with {result:?}")
            }
        }
    }

    pub fn apply(&mut self, action: Action) -> Result<(), ActionError> {
        let res = apply_action(&mut self.state, action, &mut self.sink);
        self.assert_invariants();
        res
    }

    /// Step to the next prompt, verify it belongs to `expected_seat`, apply `action`, and verify all invariants.
    pub fn act(&mut self, expected_seat: Seat, action: Action) {
        let _ = self.expect_prompt(expected_seat);
        self.apply(action)
            .unwrap_or_else(|e| panic!("action failed for {expected_seat:?}: {e:?}"));
    }

    /// Explicitly pass prompts until `predicate(&prompt)` holds (bounded against infinite loops).
    pub fn pass_until(&mut self, mut predicate: impl FnMut(&Prompt) -> bool) -> Prompt {
        for _ in 0..256 {
            let prompt = match self.step() {
                StepOutcome::NeedDecision(p) => p,
                StepOutcome::Finished(r) => {
                    panic!("pass_until: match finished ({r:?}) before predicate matched")
                }
            };
            if predicate(&prompt) {
                return prompt;
            }
            self.apply(Action::Pass).unwrap_or_else(|e| {
                panic!("pass_until: Pass rejected on {:?}: {e:?}", prompt.kind)
            });
        }
        panic!("pass_until exceeded 256 consecutive Pass steps");
    }

    /// Explicitly pass all remaining prompts sharing the current prompt label (e.g. a response/trigger window).
    pub fn all_pass_current_window(&mut self) {
        let initial_label = match self.step() {
            StepOutcome::NeedDecision(p) => p.label(),
            StepOutcome::Finished(_) => return,
        };
        for _ in 0..64 {
            let prompt = match self.step() {
                StepOutcome::NeedDecision(p) => p,
                StepOutcome::Finished(_) => return,
            };
            if prompt.label() != initial_label {
                return;
            }
            self.apply(Action::Pass)
                .unwrap_or_else(|e| panic!("all_pass_current_window: Pass rejected: {e:?}"));
        }
        panic!("all_pass_current_window exceeded 64 Pass steps");
    }
}
