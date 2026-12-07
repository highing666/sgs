//! Zero-cheating stateful AI engine for SGS (ADR-0002, ADR-0006).
//!
//! Compile-time information isolation: every public entry point accepts ONLY the acting seat's
//! projected `&PlayerView`, emit-time `&ViewEvent`s, an opaque `SeatDeterminizer`,
//! `AiPreset`, `SearchBudget`, and a deterministic `seed: u64` — NEVER authoritative engine state.

mod belief;
mod candidates;
mod draft;
mod eval;
mod evaluator;
mod observed;
mod play;
mod prior;
mod prompts;
mod respond;
mod weights;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use sgs_core::{
    Action, GameRng, GeneralId, HandNegEvidence, PlayerView, Role, SEAT_COUNT, Seat,
    SeatDeterminizer, ViewEvent,
};

pub use belief::{
    BayesianBeliefUpdater, BeliefState, BeliefUpdater, NoopBeliefUpdater, ROLE_PERM_COUNT,
    ROLE_PERMS, perm_full_roles, perm_role, role_index, sample_uniform_roles,
};
pub use candidates::{CandidateBreadth, generate_candidates, generate_candidates_with_breadth};
pub use draft::{draft_general_base_score, role_prior_multipliers, seat_distance_to_lord};
pub use eval::EvalContext;
pub use evaluator::{
    BoardFactionInput, Evaluator, Faction, FactionValues, GENERAL_ARCHETYPES, GeneralArchetype,
    GeneralArchetypeProfile, MindsetAdvisor, NoopMindsetAdvisor, StaticEvaluator,
    aggregate_faction_values, effective_hp_value, general_archetype_profile, static_equip_value,
};
pub use observed::{JudgeShadow, PublicBoardShadow, PublicSeatShadow};
pub use prior::{HeuristicPrior, PolicyPrior, ScoredCandidate};
pub use weights::EvalWeights;

use crate::eval::action_tie_key;
use crate::observed::ObservedState;

/// High-level AI strength preset configured in the Lobby.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum AiPreset {
    Fast,
    #[default]
    Standard,
    Master,
}

impl AiPreset {
    /// Base Top-K candidate breadth associated with this preset.
    #[inline]
    pub const fn default_top_k(self) -> usize {
        match self {
            AiPreset::Fast => 6,
            AiPreset::Standard => 12,
            AiPreset::Master => 24,
        }
    }

    /// Default simulation count for `SearchBudget::FixedSimulations`.
    #[inline]
    pub const fn default_simulations(self) -> u32 {
        match self {
            AiPreset::Fast => 16,
            AiPreset::Standard => 64,
            AiPreset::Master => 256,
        }
    }
}

/// Explicit per-decision compute budget passed into `AiSeat::decide` (ADR-0006).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum SearchBudget {
    /// Online room wall-clock cap (wired from `RoomSettings::ai_max_think_ms`).
    TimeLimit(Duration),
    /// Deterministic wall-clock-independent simulation count for offline `sgs-sim` runs.
    FixedSimulations(u32),
}

impl SearchBudget {
    /// Default deterministic budget derived from `preset`.
    #[inline]
    pub const fn default_for_preset(preset: AiPreset) -> Self {
        Self::FixedSimulations(preset.default_simulations())
    }

    /// Effective Top-K candidate cap derived deterministically from `(preset, budget)`
    /// without consulting wall-clock time.
    #[inline]
    fn effective_top_k(self, preset: AiPreset) -> usize {
        let base = preset.default_top_k();
        match self {
            SearchBudget::FixedSimulations(sims) => {
                if sims == 0 {
                    base.min(4)
                } else {
                    base.min((sims as usize).max(4))
                }
            }
            SearchBudget::TimeLimit(limit) => {
                if limit.is_zero() {
                    base.min(4)
                } else {
                    base
                }
            }
        }
    }
}

/// Stateful, `Send` per-`Seat` zero-cheating AI agent supporting incremental `ViewEvent`
/// observation, deterministic mid-match history rebuild, Top-K candidate generation,
/// and pluggable `PolicyPrior` scoring.
pub struct AiSeat {
    seat: Seat,
    preset: AiPreset,
    observed: ObservedState,
    belief_updater: Box<dyn BeliefUpdater>,
    prior: Box<dyn PolicyPrior>,
    weights: EvalWeights,
}

impl core::fmt::Debug for AiSeat {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AiSeat")
            .field("seat", &self.seat)
            .field("preset", &self.preset)
            .field("observed_events", &self.observed.event_count())
            .finish_non_exhaustive()
    }
}

impl AiSeat {
    /// Create a new stateful `AiSeat` using the default `HeuristicPrior`,
    /// `BayesianBeliefUpdater`, and compiled `EvalWeights`.
    pub fn new(seat: Seat, preset: AiPreset) -> Self {
        Self {
            seat,
            preset,
            observed: ObservedState::new(),
            belief_updater: Box::new(BayesianBeliefUpdater::new()),
            prior: Box::new(HeuristicPrior),
            weights: EvalWeights::default(),
        }
    }

    /// Create a new stateful `AiSeat` with a custom `PolicyPrior` adapter (e.g., tests or Phase 2 neural prior).
    pub fn with_prior(seat: Seat, preset: AiPreset, prior: Box<dyn PolicyPrior>) -> Self {
        Self {
            seat,
            preset,
            observed: ObservedState::new(),
            belief_updater: Box::new(BayesianBeliefUpdater::new()),
            prior,
            weights: EvalWeights::default(),
        }
    }

    /// Create a new stateful `AiSeat` with runtime-overridden `EvalWeights`.
    pub fn with_weights(seat: Seat, preset: AiPreset, weights: EvalWeights) -> Self {
        Self {
            seat,
            preset,
            observed: ObservedState::new(),
            belief_updater: Box::new(BayesianBeliefUpdater::new()),
            prior: Box::new(HeuristicPrior),
            weights,
        }
    }

    /// Create a new stateful `AiSeat` with a custom `BeliefUpdater` adapter (e.g., ablation or tests).
    pub fn with_belief_updater(
        seat: Seat,
        preset: AiPreset,
        belief_updater: Box<dyn BeliefUpdater>,
    ) -> Self {
        Self {
            seat,
            preset,
            observed: ObservedState::new(),
            belief_updater,
            prior: Box::new(HeuristicPrior),
            weights: EvalWeights::default(),
        }
    }

    /// Replace the active `BeliefUpdater` adapter on this `AiSeat`.
    pub fn set_belief_updater(&mut self, belief_updater: Box<dyn BeliefUpdater>) {
        self.belief_updater = belief_updater;
    }

    #[inline]
    pub const fn weights(&self) -> &EvalWeights {
        &self.weights
    }

    #[inline]
    pub fn set_weights(&mut self, weights: EvalWeights) {
        self.weights = weights;
    }

    #[inline]
    pub const fn seat(&self) -> Seat {
        self.seat
    }

    #[inline]
    pub const fn preset(&self) -> AiPreset {
        self.preset
    }

    #[inline]
    pub fn set_preset(&mut self, preset: AiPreset) {
        self.preset = preset;
    }

    /// Number of `ViewEvent`s currently absorbed by this `AiSeat`.
    #[inline]
    pub const fn observed_events(&self) -> usize {
        self.observed.event_count()
    }

    /// Read-only view of the pure public board shadow reconstructed from `&ViewEvent`.
    #[inline]
    pub const fn board_shadow(&self) -> &PublicBoardShadow {
        self.observed.shadow()
    }

    /// Read-only pure public 105-dim `Role` distribution (unmasked by private `my_role`).
    #[inline]
    pub const fn public_belief(&self) -> &[f64; ROLE_PERM_COUNT] {
        self.observed.public_belief()
    }

    /// Read-only inferred per-`Seat` `Role` marginals (`[[Lord, Loyalist, Rebel, Renegade]; 8]`)
    /// with the observer's private `my_role` consistency mask applied strictly on read.
    #[inline]
    pub fn role_marginals(&self, my_role: Role) -> [[f64; 4]; SEAT_COUNT as usize] {
        self.observed.role_marginals(self.seat, my_role)
    }

    /// Read-only 7-factor `HandNegEvidence` tracked across all 8 `Seat`s.
    #[inline]
    pub fn hand_evidence(&self) -> &HandNegEvidence {
        self.observed.hand_evidence()
    }

    /// Sample a valid 8-seat `[Role; 8]` assignment from this seat's 105-dim posterior
    /// masked by `my_role` (for Belief-Biased SO-ISMCTS determinization).
    #[inline]
    pub fn sample_roles(&self, my_role: Role, rng: &mut GameRng) -> [Role; SEAT_COUNT as usize] {
        self.observed.sample_roles(self.seat, my_role, rng)
    }

    /// Incrementally update public observation state from one viewer-scoped `ViewEvent`.
    pub fn observe(&mut self, event: &ViewEvent) {
        self.observed
            .observe(event, self.belief_updater.as_mut(), &self.weights);
    }

    /// Reset observation state and deterministically replay a seat's complete `ViewEvent` history
    /// (zero-amnesia mid-match AI takeover per ADR-0006).
    pub fn rebuild_from_history(&mut self, events: &[ViewEvent]) {
        self.observed
            .rebuild_from_history(events, self.belief_updater.as_mut(), &self.weights);
    }

    /// Deterministic role-aware general selection for `DraftLord` / `DraftOther`.
    pub fn choose_draft(
        &self,
        my_role: Role,
        candidates: &[GeneralId],
        lord_general: Option<GeneralId>,
        seed: u64,
    ) -> GeneralId {
        candidates
            .iter()
            .copied()
            .max_by(|&a, &b| {
                let sa = draft::draft_general_score(
                    self.seat,
                    my_role,
                    a,
                    lord_general,
                    self.preset,
                    seed,
                );
                let sb = draft::draft_general_score(
                    self.seat,
                    my_role,
                    b,
                    lord_general,
                    self.preset,
                    seed,
                );
                sa.cmp(&sb).then_with(|| b.0.cmp(&a.0))
            })
            .unwrap_or(GeneralId(0))
    }

    /// Generate, score via `PolicyPrior`, and rank the Top-K legal candidates for `view.my_prompt`
    /// with deterministic action-identity tie-breaking at root breadth.
    pub fn top_k_candidates(
        &self,
        view: &PlayerView,
        budget: SearchBudget,
        seed: u64,
    ) -> Vec<ScoredCandidate> {
        let top_k = budget.effective_top_k(self.preset);
        self.top_k_candidates_with_breadth(view, CandidateBreadth::Root(top_k), seed)
    }

    /// Generate, score via `PolicyPrior`, and rank legal candidates for `view.my_prompt`
    /// under an explicit depth-aware `CandidateBreadth` (`Root(K)` vs `Tree(1..=3)`).
    pub fn top_k_candidates_with_breadth(
        &self,
        view: &PlayerView,
        breadth: CandidateBreadth,
        seed: u64,
    ) -> Vec<ScoredCandidate> {
        let ctx = EvalContext::build(view, &self.observed, self.preset);
        let limit = breadth.max_candidates();
        // At root, generate a wider pool before prior scoring so custom priors see all primary
        // candidates, then truncate to `limit` after sorting by `(score, action_tie_key)`.
        let gen_breadth = match breadth {
            CandidateBreadth::Root(k) => CandidateBreadth::Root(k.max(24)),
            CandidateBreadth::Tree(k) => CandidateBreadth::Tree(k),
        };
        let raw = generate_candidates_with_breadth(&ctx, view, gen_breadth);
        let mut scored = self.prior.score_candidates(&ctx, view, &raw);
        scored.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| action_tie_key(seed, &b.action).cmp(&action_tie_key(seed, &a.action)))
        });
        scored.truncate(limit);
        scored
    }

    /// Choose a legal `Action` for `view.my_prompt` using precomputed `EvalContext`,
    /// Top-K candidate generation, `PolicyPrior`, and deterministic tie-breaking.
    ///
    /// `determinizer` is accepted here to establish the M4 SO-ISMCTS zero-cheat seam
    /// without ever exposing raw engine state to `sgs-ai`.
    pub fn decide(
        &mut self,
        view: &PlayerView,
        determinizer: Option<SeatDeterminizer>,
        budget: SearchBudget,
        seed: u64,
    ) -> Action {
        if let Some(det) = determinizer {
            debug_assert_eq!(
                det.viewer_seat(),
                self.seat,
                "SeatDeterminizer viewer_seat must match AiSeat::seat"
            );
        }

        if view.my_prompt.is_none() {
            return Action::Pass;
        }

        let ranked = self.top_k_candidates(view, budget, seed);
        ranked.into_iter().next().map_or(Action::Pass, |c| c.action)
    }
}
