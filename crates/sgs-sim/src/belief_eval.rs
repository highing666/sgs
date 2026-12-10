//! Round-2-end hidden `Role` inference snapshot evaluation and aggregation (M5 Tier 1).

use serde::{Deserialize, Serialize};
use sgs_ai::{ROLE_PERM_COUNT, perm_full_roles, perm_role, role_index};
use sgs_core::{Role, SEAT_COUNT, Seat};

use crate::stats::{
    AurocResult, compute_binary_auroc, exact_binomial_upper_tail_p,
    perm_105_log_likelihood_and_brier,
};

/// Expected Top-1 accuracy under class-proportional random guessing:
/// `(2/7)^2 + (4/7)^2 + (1/7)^2 = 21/49 = 3/7 ≈ 42.86%` (`42.9%`).
pub const UNIFORM_ROLE_BASELINE: f64 = 3.0 / 7.0;

/// Majority-class (`Rebel`) Top-1 baseline across the 7 non-Lord seats: `4/7 ≈ 57.14%`.
pub const MAJORITY_REBEL_BASELINE: f64 = 4.0 / 7.0;

/// M5 Tier 1 minimum Loyalist-vs-Rebel binary AUROC gate (`>= 0.72`).
pub const M5_MIN_AUROC: f64 = 0.72;

/// M5 Tier 1 one-sided statistical significance level (`p < 0.01`).
pub const M5_BELIEF_ALPHA: f64 = 0.01;

/// Canonical description of the pre-game prior used for 105-permutation calibration comparisons.
pub const PRE_GAME_PRIOR_DESCRIPTION: &str = "uniform pre-game legal permutation prior (1/105 for Seat::LORD public posterior; 1/M(my_role) with M in {30, 60, 15} for alive non-Lord private posteriors)";

/// Raw Round-2-end belief snapshot captured at the first `GameEvent::RoundStarted { round: 3 }`.
#[derive(Clone, Debug, PartialEq)]
pub struct Round2MatchBeliefInput {
    pub true_roles: [Role; SEAT_COUNT as usize],
    pub alive: [bool; SEAT_COUNT as usize],
    pub revealed: [Option<Role>; SEAT_COUNT as usize],
    pub seat_public_beliefs: [[f64; ROLE_PERM_COUNT]; SEAT_COUNT as usize],
    pub seat_marginals: [[[f64; 4]; SEAT_COUNT as usize]; SEAT_COUNT as usize],
}

/// Compact per-match evaluated statistics for one observer group (Primary Lord or Secondary non-Lord).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObserverMatchSample {
    pub top1_correct: usize,
    pub top1_total: usize,
    /// `(score, is_rebel)` pairs strictly over alive hidden targets whose true `Role ∈ {Loyalist, Rebel}`.
    pub auroc_samples: Vec<(f64, bool)>,
    pub perm_eval_count: usize,
    pub log_likelihood_sum: f64,
    pub prior_log_likelihood_sum: f64,
    pub brier_sum: f64,
    pub prior_brier_sum: f64,
}

/// Compact per-match Round-2-end hidden `Role` evaluation sample stored on `GameSummary`.
#[derive(Clone, Debug, PartialEq)]
pub struct Round2MatchBeliefSample {
    pub primary_lord: ObserverMatchSample,
    pub secondary_non_lord: ObserverMatchSample,
}

/// Aggregated hidden `Role` inference metrics for an observer group across all evaluated matches.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BeliefObserverMetrics {
    pub evaluated_targets: usize,
    pub top1_correct: usize,
    pub top1_accuracy: f64,
    pub lift_vs_uniform: f64,
    pub lift_vs_majority: f64,
    pub top1_p_value_vs_majority: f64,
    pub loyalist_vs_rebel_auroc: Option<AurocResult>,
    pub perm_evaluations: usize,
    pub mean_log_likelihood: f64,
    pub prior_mean_log_likelihood: f64,
    pub log_likelihood_gain: f64,
    pub mean_brier: f64,
    pub prior_mean_brier: f64,
    pub brier_improvement: f64,
}

/// Aggregate Round-2-end hidden `Role` inference report across a batch of AI self-play matches.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Round2BeliefReport {
    pub matches_evaluated: usize,
    pub early_finish_matches: usize,
    pub prior_description: String,
    pub primary_lord: BeliefObserverMetrics,
    pub secondary_non_lord: BeliefObserverMetrics,
}

fn find_true_perm_idx(true_roles: &[Role; SEAT_COUNT as usize]) -> Option<usize> {
    (0..ROLE_PERM_COUNT).find(|&pi| perm_full_roles(pi) == *true_roles)
}

/// Predict the argmax hidden `Role` over `{Loyalist, Rebel, Renegade}` from a seat's marginal row.
fn argmax_hidden_role(marginal: [f64; 4]) -> Role {
    let candidates = [
        (Role::Loyalist, marginal[role_index(Role::Loyalist)]),
        (Role::Rebel, marginal[role_index(Role::Rebel)]),
        (Role::Renegade, marginal[role_index(Role::Renegade)]),
    ];
    let mut best_role = candidates[0].0;
    let mut best_prob = candidates[0].1;
    for &(role, prob) in candidates.iter().skip(1) {
        if prob > best_prob {
            best_role = role;
            best_prob = prob;
        }
    }
    best_role
}

/// Conditional score `P(Rebel) / (P(Loyalist) + P(Rebel))` for Loyalist-vs-Rebel binary AUROC.
fn rebel_vs_loyalist_score(marginal: [f64; 4]) -> f64 {
    let p_loy = marginal[role_index(Role::Loyalist)].max(0.0);
    let p_reb = marginal[role_index(Role::Rebel)].max(0.0);
    let denom = p_loy + p_reb;
    if denom > 0.0 && denom.is_finite() {
        (p_reb / denom).clamp(0.0, 1.0)
    } else {
        0.5
    }
}

/// Mask a 105-dim public belief by observer `(seat, my_role)` and compute normalized posterior
/// plus the exact uniform pre-game prior over all legal permutations compatible with `(seat, my_role)`.
fn observer_masked_perm_and_prior(
    public_belief: &[f64; ROLE_PERM_COUNT],
    observer_seat: Seat,
    observer_role: Role,
) -> ([f64; ROLE_PERM_COUNT], [f64; ROLE_PERM_COUNT]) {
    let mut posterior = [0.0f64; ROLE_PERM_COUNT];
    let mut prior = [0.0f64; ROLE_PERM_COUNT];
    let mut post_sum = 0.0f64;
    let mut compat_count = 0usize;

    for pi in 0..ROLE_PERM_COUNT {
        let compat = observer_seat == Seat::LORD || perm_role(pi, observer_seat) == observer_role;
        if !compat {
            continue;
        }
        compat_count += 1;
        prior[pi] = 1.0;
        let w = public_belief[pi];
        if w.is_finite() && w > 0.0 {
            posterior[pi] = w;
            post_sum += w;
        }
    }

    if compat_count > 0 {
        let inv_prior = 1.0 / (compat_count as f64);
        for p in &mut prior {
            *p *= inv_prior;
        }
    } else {
        prior.fill(1.0 / (ROLE_PERM_COUNT as f64));
    }

    if post_sum > 0.0 && post_sum.is_finite() {
        let inv_post = 1.0 / post_sum;
        for p in &mut posterior {
            *p *= inv_post;
        }
    } else {
        posterior = prior;
    }

    (posterior, prior)
}

fn evaluate_observer_into(
    input: &Round2MatchBeliefInput,
    true_perm_idx: Option<usize>,
    observer_idx: usize,
    out: &mut ObserverMatchSample,
) {
    let observer_seat = Seat(observer_idx as u8);
    let observer_role = input.true_roles[observer_idx];
    let marginals = &input.seat_marginals[observer_idx];

    // Evaluate ONLY alive non-Lord seats whose Role is still hidden, excluding observer itself.
    for target_idx in 1..usize::from(SEAT_COUNT) {
        if target_idx == observer_idx {
            continue;
        }
        if !input.alive[target_idx] || input.revealed[target_idx].is_some() {
            continue;
        }
        let target_role = input.true_roles[target_idx];
        let row = marginals[target_idx];

        out.top1_total += 1;
        if argmax_hidden_role(row) == target_role {
            out.top1_correct += 1;
        }

        // Loyalist-vs-Rebel binary AUROC strictly excludes true Renegade.
        match target_role {
            Role::Rebel => out.auroc_samples.push((rebel_vs_loyalist_score(row), true)),
            Role::Loyalist => out
                .auroc_samples
                .push((rebel_vs_loyalist_score(row), false)),
            Role::Renegade | Role::Lord => {}
        }
    }

    if let Some(pi) = true_perm_idx {
        let (posterior, prior) = observer_masked_perm_and_prior(
            &input.seat_public_beliefs[observer_idx],
            observer_seat,
            observer_role,
        );
        let (ll, brier) = perm_105_log_likelihood_and_brier(&posterior, pi);
        let (prior_ll, prior_brier) = perm_105_log_likelihood_and_brier(&prior, pi);
        out.perm_eval_count += 1;
        out.log_likelihood_sum += ll;
        out.prior_log_likelihood_sum += prior_ll;
        out.brier_sum += brier;
        out.prior_brier_sum += prior_brier;
    }
}

/// Evaluate a single match's Round-2-end hidden `Role` snapshot into compact Primary (`Seat::LORD`)
/// and Secondary (all alive non-Lord observers' private `role_marginals`) samples.
pub fn evaluate_round2_snapshot(input: &Round2MatchBeliefInput) -> Round2MatchBeliefSample {
    let true_perm_idx = find_true_perm_idx(&input.true_roles);
    let mut primary_lord = ObserverMatchSample::default();
    let mut secondary_non_lord = ObserverMatchSample::default();

    if input.alive[Seat::LORD.index()] {
        evaluate_observer_into(input, true_perm_idx, Seat::LORD.index(), &mut primary_lord);
    }

    for obs in 1..usize::from(SEAT_COUNT) {
        if !input.alive[obs] {
            continue;
        }
        evaluate_observer_into(input, true_perm_idx, obs, &mut secondary_non_lord);
    }

    Round2MatchBeliefSample {
        primary_lord,
        secondary_non_lord,
    }
}

fn finalize_observer_metrics(
    samples: impl Iterator<Item = impl std::borrow::Borrow<ObserverMatchSample>>,
) -> BeliefObserverMetrics {
    let mut evaluated_targets = 0usize;
    let mut top1_correct = 0usize;
    let mut auroc_samples = Vec::new();
    let mut perm_evaluations = 0usize;
    let mut ll_sum = 0.0f64;
    let mut prior_ll_sum = 0.0f64;
    let mut brier_sum = 0.0f64;
    let mut prior_brier_sum = 0.0f64;

    for sample_ref in samples {
        let s = sample_ref.borrow();
        evaluated_targets += s.top1_total;
        top1_correct += s.top1_correct;
        auroc_samples.extend_from_slice(&s.auroc_samples);
        perm_evaluations += s.perm_eval_count;
        ll_sum += s.log_likelihood_sum;
        prior_ll_sum += s.prior_log_likelihood_sum;
        brier_sum += s.brier_sum;
        prior_brier_sum += s.prior_brier_sum;
    }

    let top1_accuracy = if evaluated_targets > 0 {
        (top1_correct as f64) / (evaluated_targets as f64)
    } else {
        0.0
    };
    let lift_vs_uniform = top1_accuracy - UNIFORM_ROLE_BASELINE;
    let lift_vs_majority = top1_accuracy - MAJORITY_REBEL_BASELINE;
    let top1_p_value_vs_majority =
        exact_binomial_upper_tail_p(top1_correct, evaluated_targets, MAJORITY_REBEL_BASELINE);
    let loyalist_vs_rebel_auroc = compute_binary_auroc(&auroc_samples);

    let (mean_log_likelihood, prior_mean_log_likelihood, mean_brier, prior_mean_brier) =
        if perm_evaluations > 0 {
            let inv = 1.0 / (perm_evaluations as f64);
            (
                ll_sum * inv,
                prior_ll_sum * inv,
                brier_sum * inv,
                prior_brier_sum * inv,
            )
        } else {
            (0.0, 0.0, 0.0, 0.0)
        };

    BeliefObserverMetrics {
        evaluated_targets,
        top1_correct,
        top1_accuracy,
        lift_vs_uniform,
        lift_vs_majority,
        top1_p_value_vs_majority,
        loyalist_vs_rebel_auroc,
        perm_evaluations,
        mean_log_likelihood,
        prior_mean_log_likelihood,
        log_likelihood_gain: mean_log_likelihood - prior_mean_log_likelihood,
        mean_brier,
        prior_mean_brier,
        brier_improvement: prior_mean_brier - mean_brier,
    }
}

/// Aggregate per-match Round-2-end snapshots across a suite of matches.
///
/// Entries equal to `None` represent matches that finished before Round 3 started and are counted
/// in `early_finish_matches` without distorting inference accuracy or calibration metrics.
pub fn aggregate_round2_beliefs(
    per_match: &[Option<Round2MatchBeliefSample>],
) -> Round2BeliefReport {
    let mut matches_evaluated = 0usize;
    let mut early_finish_matches = 0usize;
    for entry in per_match {
        if entry.is_some() {
            matches_evaluated += 1;
        } else {
            early_finish_matches += 1;
        }
    }

    let primary_lord = finalize_observer_metrics(
        per_match
            .iter()
            .filter_map(|e| e.as_ref().map(|s| &s.primary_lord)),
    );
    let secondary_non_lord = finalize_observer_metrics(
        per_match
            .iter()
            .filter_map(|e| e.as_ref().map(|s| &s.secondary_non_lord)),
    );

    Round2BeliefReport {
        matches_evaluated,
        early_finish_matches,
        prior_description: PRE_GAME_PRIOR_DESCRIPTION.to_string(),
        primary_lord,
        secondary_non_lord,
    }
}
