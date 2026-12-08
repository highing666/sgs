//! Bounded, deduplicated Top-K legal candidate generation across all 11 `PromptKind` variants.

use sgs_core::{Action, CardColor, CardId, CardView, PlayerView, PromptKind};

use crate::eval::EvalContext;
use crate::{play, prompts, respond};

/// Depth-aware candidate generation breadth separating rich root exploration (`K = 8..16`)
/// from narrow tree-interior branching (`1..=3`) for M4 SO-ISMCTS combinatorial windows.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum CandidateBreadth {
    /// Root decision node: generate up to `K` diverse tactical anchors across combinatorial windows.
    Root(usize),
    /// Interior search tree node (`depth > 0`): narrow combinatorial windows to `1..=3` top actions.
    Tree(usize),
}

impl CandidateBreadth {
    /// Effective upper bound on returned candidates (clamped to `>= 1`; `Tree` clamped to `1..=3`).
    #[inline]
    pub const fn max_candidates(self) -> usize {
        match self {
            Self::Root(k) => {
                if k == 0 {
                    1
                } else {
                    k
                }
            }
            Self::Tree(k) => {
                if k <= 1 {
                    1
                } else if k >= 3 {
                    3
                } else {
                    k
                }
            }
        }
    }

    /// Whether this breadth corresponds to an interior tree node (`depth > 0`).
    #[inline]
    pub const fn is_tree(self) -> bool {
        matches!(self, Self::Tree(_))
    }

    /// Per-window combinatorial anchor cap: `root_cap` (clamped by `Root(k)`) at root,
    /// or `1..=3` at interior tree depth.
    #[inline]
    pub(crate) const fn window_cap(self, root_cap: usize) -> usize {
        let cap = self.max_candidates();
        if self.is_tree() {
            cap
        } else if root_cap < cap {
            root_cap
        } else {
            cap
        }
    }
}

/// Canonicalize an unordered set of `CardId`s so semantically identical card subsets deduplicate.
#[inline]
pub(crate) fn canonicalize_cards(mut cards: Vec<CardId>) -> Vec<CardId> {
    cards.sort_unstable_by_key(|c| c.0);
    cards.dedup();
    cards
}

/// Shared 【丈八蛇矛】 (`Spear`) value-ranked color-pair generator (cheapest overall, Red+Red,
/// Black+Black, and Colorless Red+Black) used by both `PlayPhase` and `RespondCard`.
pub(crate) fn generate_spear_color_pairs(
    ranked: &[(i32, CardView)],
    include_extras: bool,
) -> Vec<(CardView, CardView)> {
    if ranked.len() < 2 {
        return Vec::new();
    }
    let reds: Vec<(i32, CardView)> = ranked
        .iter()
        .copied()
        .filter(|&(_, c)| c.color == CardColor::Red)
        .collect();
    let blacks: Vec<(i32, CardView)> = ranked
        .iter()
        .copied()
        .filter(|&(_, c)| c.color == CardColor::Black)
        .collect();

    let mut pairs: Vec<(CardView, CardView)> = Vec::new();
    let mut push_pair = |a: CardView, b: CardView| {
        if a.id == b.id {
            return;
        }
        let ordered = if a.id.0 < b.id.0 { (a, b) } else { (b, a) };
        if !pairs
            .iter()
            .any(|&(x, y)| x.id == ordered.0.id && y.id == ordered.1.id)
        {
            pairs.push(ordered);
        }
    };

    // 1. Cheapest overall pair
    push_pair(ranked[0].1, ranked[1].1);
    // 2. Explicit Red+Red pairs (bypasses RenwangShield + supports AllCardsRed range bypass)
    if reds.len() >= 2 {
        push_pair(reds[0].1, reds[1].1);
        if include_extras && reds.len() >= 3 {
            push_pair(reds[0].1, reds[2].1);
        }
    }
    // 3. Explicit Black+Black pairs
    if blacks.len() >= 2 {
        push_pair(blacks[0].1, blacks[1].1);
        if include_extras && blacks.len() >= 3 {
            push_pair(blacks[0].1, blacks[2].1);
        }
    }
    // 4. Explicit Colorless (Red+Black) pairs (bypasses RenwangShield!)
    if !reds.is_empty() && !blacks.is_empty() {
        push_pair(reds[0].1, blacks[0].1);
        if include_extras {
            if reds.len() >= 2 {
                push_pair(reds[1].1, blacks[0].1);
            }
            if blacks.len() >= 2 {
                push_pair(reds[0].1, blacks[1].1);
            }
        }
    }
    pairs
}

/// Generate a bounded, deduplicated list of legal candidate `Action`s for `view.my_prompt`
/// using root-level breadth (`CandidateBreadth::Root(max_candidates)`).
///
/// Always returns at least one legal `Action` whenever `view.my_prompt` is `Some`.
/// Used by `AiSeat` before `PolicyPrior` scoring (and by M4 SO-ISMCTS combinatorial windows).
pub fn generate_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    max_candidates: usize,
) -> Vec<Action> {
    generate_candidates_with_breadth(ctx, view, CandidateBreadth::Root(max_candidates))
}

/// Generate a depth-aware, bounded, deduplicated list of legal candidate `Action`s
/// for `view.my_prompt`.
///
/// - `CandidateBreadth::Root(k)` exposes rich deterministic Top-K (`K = 8..16`) tactical anchors
///   across all 6 core and 7 medium combinatorial windows.
/// - `CandidateBreadth::Tree(k)` narrows combinatorial windows to `1..=3` high-value actions to
///   control interior search branching while preserving fallback opt-out actions when `k > 1`.
pub fn generate_candidates_with_breadth(
    ctx: &EvalContext,
    view: &PlayerView,
    breadth: CandidateBreadth,
) -> Vec<Action> {
    let Some(prompt) = view.my_prompt.as_ref() else {
        return vec![Action::Pass];
    };
    let cap = breadth.max_candidates();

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
        } => {
            play::generate_play_phase_candidates(ctx, view, playable_cards, usable_skills, breadth)
        }
        PromptKind::RespondCard { .. } => respond::generate_respond_candidates(ctx, view, breadth),
        PromptKind::ChooseZoneCard { .. } => {
            prompts::generate_choose_zone_candidates(ctx, view, cap)
        }
        PromptKind::GuanxingArrange { .. } => {
            prompts::generate_guanxing_candidates(ctx, view, breadth)
        }
        PromptKind::DistributeCards { .. } => {
            prompts::generate_distribute_candidates(ctx, view, breadth)
        }
        PromptKind::SelectCards { .. } => {
            prompts::generate_select_cards_candidates(ctx, view, breadth)
        }
        PromptKind::SelectTargets { .. } => {
            prompts::generate_select_targets_candidates(ctx, view, breadth)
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
