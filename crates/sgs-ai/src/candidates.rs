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

/// Score, stably sort descending by heuristic priority, and truncate `candidates` to
/// `max_candidates.max(1)`. When `preserve_fallback` is `Some(fallback)` and `cap > 1`,
/// ensures `fallback` remains present in the returned Top-K set so `PolicyPrior` can still
/// opt out even under tight candidate caps.
pub(crate) fn trim_top_k_candidates(
    candidates: Vec<Action>,
    max_candidates: usize,
    preserve_fallback: Option<Action>,
    scorer: impl Fn(&Action) -> i32,
) -> Vec<Action> {
    let cap = max_candidates.max(1);
    if candidates.len() <= cap {
        return candidates;
    }
    let mut ranked: Vec<(i32, usize, Action)> = candidates
        .into_iter()
        .enumerate()
        .map(|(idx, a)| (scorer(&a), idx, a))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut trimmed: Vec<Action> = ranked.into_iter().take(cap).map(|(_, _, a)| a).collect();
    if let Some(fallback) = preserve_fallback
        && cap > 1
        && !trimmed.contains(&fallback)
    {
        trimmed.pop();
        trimmed.push(fallback);
    }
    trimmed
}
