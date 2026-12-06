//! Bounded, deduplicated Top-K legal candidate generation across all 11 `PromptKind` variants.

use sgs_core::{Action, PlayerView, PromptKind};

use crate::eval::EvalContext;
use crate::{play, prompts, respond};

/// Generate a bounded, deduplicated list of legal candidate `Action`s for `view.my_prompt`.
///
/// Always returns at least one legal `Action` whenever `view.my_prompt` is `Some`.
/// Used by `AiSeat` before `PolicyPrior` scoring (and by M4 SO-ISMCTS combinatorial windows).
pub fn generate_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    max_candidates: usize,
) -> Vec<Action> {
    let Some(prompt) = view.my_prompt.as_ref() else {
        return vec![Action::Pass];
    };
    let cap = max_candidates.max(1);

    match &prompt.kind {
        PromptKind::DraftLord { candidates } | PromptKind::DraftOther { candidates, .. } => {
            let mut out = Vec::with_capacity(candidates.len().min(cap));
            for &general_id in candidates {
                let act = Action::PickGeneral { general_id };
                if !out.contains(&act) {
                    out.push(act);
                    if out.len() >= cap {
                        break;
                    }
                }
            }
            if out.is_empty() {
                out.push(Action::Pass);
            }
            out
        }
        PromptKind::PlayPhase {
            playable_cards,
            usable_skills,
        } => play::generate_play_phase_candidates(ctx, view, playable_cards, usable_skills, cap),
        PromptKind::RespondCard { .. } => respond::generate_respond_candidates(ctx, view, cap),
        PromptKind::ChooseZoneCard { .. } => {
            prompts::generate_choose_zone_candidates(ctx, view, cap)
        }
        PromptKind::GuanxingArrange { .. } => prompts::generate_guanxing_candidates(ctx, view),
        PromptKind::DistributeCards { .. } => prompts::generate_distribute_candidates(ctx, view),
        PromptKind::SelectCards { .. } => prompts::generate_select_cards_candidates(ctx, view, cap),
        PromptKind::SelectTargets { .. } => {
            prompts::generate_select_targets_candidates(ctx, view, cap)
        }
        PromptKind::ChooseTriggerSkill { .. } => {
            prompts::generate_trigger_skill_candidates(ctx, view, cap)
        }
        PromptKind::ChooseOption { .. } => {
            let mut out = prompts::generate_choose_option_candidates(view);
            out.truncate(cap);
            out
        }
    }
}
