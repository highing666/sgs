//! Zero-cheating stateful AI engine for SGS (ADR-0002, ADR-0006).
//!
//! Compile-time information isolation: every public entry point accepts ONLY the acting seat's
//! projected `&PlayerView`, emit-time `&ViewEvent`s, an opaque `SeatDeterminizer`,
//! `AiPreset`, `SearchBudget`, and a deterministic `seed: u64` — NEVER `&GameState`.

mod candidates;
mod eval;
mod observed;
mod play;
mod prior;
mod prompts;
mod respond;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use sgs_core::{Action, GeneralId, PlayerView, Role, Seat, SeatDeterminizer, ViewEvent};

pub use candidates::generate_candidates;
pub use eval::EvalContext;
pub use prior::{HeuristicPrior, PolicyPrior, ScoredCandidate};

use crate::eval::{action_tie_key, my_seat};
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
    prior: Box<dyn PolicyPrior>,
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
    /// Create a new stateful `AiSeat` using the default `HeuristicPrior`.
    pub fn new(seat: Seat, preset: AiPreset) -> Self {
        Self {
            seat,
            preset,
            observed: ObservedState::new(),
            prior: Box::new(HeuristicPrior),
        }
    }

    /// Create a new stateful `AiSeat` with a custom `PolicyPrior` adapter (e.g., tests or Phase 2 neural prior).
    pub fn with_prior(seat: Seat, preset: AiPreset, prior: Box<dyn PolicyPrior>) -> Self {
        Self {
            seat,
            preset,
            observed: ObservedState::new(),
            prior,
        }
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

    /// Incrementally update public observation state from one viewer-scoped `ViewEvent`.
    pub fn observe(&mut self, event: &ViewEvent) {
        self.observed.observe(event);
    }

    /// Reset observation state and deterministically replay a seat's complete `ViewEvent` history
    /// (zero-amnesia mid-match AI takeover per ADR-0006).
    pub fn rebuild_from_history(&mut self, events: &[ViewEvent]) {
        self.observed.rebuild_from_history(events);
    }

    /// Deterministic role-aware general selection for `DraftLord` / `DraftOther`.
    pub fn choose_draft(
        &self,
        my_role: Role,
        candidates: &[GeneralId],
        lord_general: Option<GeneralId>,
        seed: u64,
    ) -> GeneralId {
        choose_draft_general(my_role, candidates, lord_general, self.preset, seed)
    }

    /// Generate, score via `PolicyPrior`, and rank the Top-K legal candidates for `view.my_prompt`
    /// with deterministic action-identity tie-breaking.
    pub fn top_k_candidates(
        &self,
        view: &PlayerView,
        budget: SearchBudget,
        seed: u64,
    ) -> Vec<ScoredCandidate> {
        let ctx = EvalContext::build(view, &self.observed, self.preset);
        let top_k = budget.effective_top_k(self.preset);
        // Generate a wider pool before prior scoring so custom priors see all primary candidates,
        // then truncate to `top_k` after sorting by `(score, action_tie_key)`.
        let gen_limit = top_k.max(24);
        let raw = generate_candidates(&ctx, view, gen_limit);
        let mut scored = self.prior.score_candidates(&ctx, view, &raw);
        scored.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| action_tie_key(seed, &b.action).cmp(&action_tie_key(seed, &a.action)))
        });
        scored.truncate(top_k);
        scored
    }

    /// Choose a legal `Action` for `view.my_prompt` using precomputed `EvalContext`,
    /// Top-K candidate generation, `PolicyPrior`, and deterministic tie-breaking.
    ///
    /// `determinizer` is accepted here to establish the M4 SO-ISMCTS zero-cheat seam
    /// without ever exposing `&GameState` to `sgs-ai`.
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

/// Deterministic role-aware general selection for `DraftLord` / `DraftOther` (including
/// parallel non-Lord drafting in `sgs-server`).
pub fn choose_draft_general(
    my_role: Role,
    candidates: &[GeneralId],
    lord_general: Option<GeneralId>,
    preset: AiPreset,
    seed: u64,
) -> GeneralId {
    candidates
        .iter()
        .copied()
        .max_by(|&a, &b| {
            let sa = eval::draft_general_score(my_role, a, lord_general, preset, seed);
            let sb = eval::draft_general_score(my_role, b, lord_general, preset, seed);
            sa.cmp(&sb).then_with(|| b.0.cmp(&a.0))
        })
        .unwrap_or(GeneralId(0))
}

/// Temporary thin stateless compatibility shim delegating to [`AiSeat`] while `sgs-server`
/// and `sgs-sim` are migrated to stateful `AiSeat` in the contract step (#65).
pub fn choose_action(view: &PlayerView, preset: AiPreset, seed: u64) -> Action {
    let seat = my_seat(view).unwrap_or(Seat::LORD);
    let mut ai = AiSeat::new(seat, preset);
    ai.decide(view, None, SearchBudget::default_for_preset(preset), seed)
}
