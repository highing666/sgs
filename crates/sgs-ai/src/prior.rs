//! Pluggable `PolicyPrior` seam (ADR-0006) satisfied by `HeuristicPrior` and test adapters.

use sgs_core::{Action, PlayerView, PromptKind, Role, Seat};

use crate::draft::draft_general_base_score;
use crate::eval::EvalContext;
use crate::{play, prompts, respond};

/// A legal candidate `Action` paired with its `PolicyPrior` heuristic/prior score.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScoredCandidate {
    pub action: Action,
    pub score: i32,
}

/// Pluggable candidate scoring seam for `AiSeat` (and future M4 SO-ISMCTS / Phase 2 distilled priors).
pub trait PolicyPrior: Send + Sync {
    /// Score a single candidate `Action` given precomputed `EvalContext` and `PlayerView`.
    /// Higher score = more preferred.
    fn score_action(&self, ctx: &EvalContext, view: &PlayerView, action: &Action) -> i32;

    /// Score a slice of candidate `Action`s.
    fn score_candidates(
        &self,
        ctx: &EvalContext,
        view: &PlayerView,
        candidates: &[Action],
    ) -> Vec<ScoredCandidate> {
        candidates
            .iter()
            .map(|action| ScoredCandidate {
                action: action.clone(),
                score: self.score_action(ctx, view, action),
            })
            .collect()
    }
}

/// Default zero-cheating M3.5 heuristic `PolicyPrior` backed by precomputed `EvalContext`.
#[derive(Copy, Clone, Debug, Default)]
pub struct HeuristicPrior;

impl PolicyPrior for HeuristicPrior {
    fn score_action(&self, ctx: &EvalContext, view: &PlayerView, action: &Action) -> i32 {
        let Some(prompt) = view.my_prompt.as_ref() else {
            return 0;
        };

        match &prompt.kind {
            PromptKind::DraftLord { .. } => match action {
                Action::PickGeneral { general_id } => {
                    draft_general_base_score(Seat::LORD, Role::Lord, *general_id, None)
                }
                _ => -500,
            },
            PromptKind::DraftOther { lord_general, .. } => match action {
                Action::PickGeneral { general_id } => draft_general_base_score(
                    ctx.me().unwrap_or(Seat(1)),
                    ctx.my_role(),
                    *general_id,
                    Some(*lord_general),
                ),
                _ => -500,
            },
            PromptKind::PlayPhase {
                playable_cards,
                usable_skills,
            } => play::score_play_phase_action(ctx, view, playable_cards, usable_skills, action),
            PromptKind::RespondCard { .. } => respond::score_respond_action(ctx, view, action),
            PromptKind::ChooseZoneCard { .. } => {
                prompts::score_choose_zone_action(ctx, view, action)
            }
            PromptKind::GuanxingArrange { .. } => match action {
                Action::SubmitGuanxing { .. } => 100,
                _ => -500,
            },
            PromptKind::DistributeCards { .. } => {
                prompts::score_distribute_action(ctx, view, action)
            }
            PromptKind::SelectCards { .. } => prompts::score_select_cards_action(ctx, view, action),
            PromptKind::SelectTargets { .. } => {
                prompts::score_select_targets_action(ctx, view, action)
            }
            PromptKind::ChooseTriggerSkill { .. } => {
                prompts::score_trigger_skill_action(ctx, view, action)
            }
            PromptKind::ChooseOption { .. } => {
                prompts::score_choose_option_action(ctx, view, action)
            }
        }
    }
}
