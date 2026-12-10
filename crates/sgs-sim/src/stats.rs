//! Exact deterministic mathematical statistics helpers for M5 Tier 1 belief evaluation.

use serde::{Deserialize, Serialize};
use sgs_ai::ROLE_PERM_COUNT;

/// Lower probability floor used when computing log-likelihood so zero-mass entries stay finite.
const LOG_PROB_FLOOR: f64 = 1e-12;

/// Result of binary AUROC and one-sided Mann-Whitney U significance testing (`H1: AUROC > 0.5`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AurocResult {
    pub auroc: f64,
    pub mann_whitney_u: f64,
    pub p_value: f64,
    pub positive_count: usize,
    pub negative_count: usize,
}

/// Natural log of the Gamma function via the 9-term Lanczos approximation (`g = 7`).
pub(crate) fn ln_gamma(z: f64) -> f64 {
    const G: f64 = 7.0;
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];

    if z < 0.5 {
        let pi = std::f64::consts::PI;
        return pi.ln() - (pi * z).sin().ln() - ln_gamma(1.0 - z);
    }

    let z_minus_1 = z - 1.0;
    let mut x = COEFFS[0];
    for (i, &c) in COEFFS.iter().enumerate().skip(1) {
        x += c / (z_minus_1 + i as f64);
    }
    let t = z_minus_1 + G + 0.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (z_minus_1 + 0.5) * t.ln() - t + x.ln()
}

/// Complementary error function `erfc(x)` using Abramowitz & Stegun 7.1.26.
pub(crate) fn erfc_approx(x: f64) -> f64 {
    let abs_x = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * abs_x);
    let poly = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let erfc_pos = (poly * (-abs_x * abs_x).exp()).clamp(0.0, 1.0);
    if x >= 0.0 { erfc_pos } else { 2.0 - erfc_pos }
}

/// Standard normal upper-tail survival probability `P(Z >= z)`.
pub(crate) fn normal_upper_tail(z: f64) -> f64 {
    (0.5 * erfc_approx(z / std::f64::consts::SQRT_2)).clamp(0.0, 1.0)
}

fn log_sum_exp(values: impl Iterator<Item = f64>) -> f64 {
    let items: Vec<f64> = values.collect();
    if items.is_empty() {
        return f64::NEG_INFINITY;
    }
    let max_v = items
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, |acc, v| acc.max(v));
    if !max_v.is_finite() {
        return max_v;
    }
    let sum: f64 = items.iter().map(|&v| (v - max_v).exp()).sum();
    max_v + sum.ln()
}

/// Exact one-sided binomial upper-tail p-value `P(X >= successes)` for `X ~ Binomial(trials, p0)`.
///
/// Uses `ln_gamma` and log-sum-exp over the smaller tail so large sample sizes (e.g., `n = 7,000+`)
/// remain exact and free of floating-point overflow or catastrophic cancellation.
pub fn exact_binomial_upper_tail_p(successes: usize, trials: usize, p0: f64) -> f64 {
    if trials == 0 || successes == 0 {
        return 1.0;
    }
    if successes > trials {
        return 0.0;
    }
    if p0 <= 0.0 {
        return 0.0;
    }
    if p0 >= 1.0 {
        return 1.0;
    }

    let n = trials as f64;
    let ln_n_fact = ln_gamma(n + 1.0);
    let ln_p = p0.ln();
    let ln_q = (1.0 - p0).ln();

    let ln_pmf = |k: usize| -> f64 {
        let kf = k as f64;
        let rem = (trials - k) as f64;
        ln_n_fact - ln_gamma(kf + 1.0) - ln_gamma(rem + 1.0) + kf * ln_p + rem * ln_q
    };

    if (successes as f64) > n * p0 {
        let log_upper = log_sum_exp((successes..=trials).map(ln_pmf));
        log_upper.exp().clamp(0.0, 1.0)
    } else {
        let log_lower = log_sum_exp((0..successes).map(ln_pmf));
        (1.0 - log_lower.exp()).clamp(0.0, 1.0)
    }
}

/// Compute exact binary AUROC (with mid-rank tie handling) and one-sided tie-corrected
/// Mann-Whitney U asymptotic p-value testing `H1: AUROC > 0.5`.
///
/// Each sample is `(score, is_positive)`. Returns `None` if either class is empty.
pub fn compute_binary_auroc(samples: &[(f64, bool)]) -> Option<AurocResult> {
    let positive_count = samples.iter().filter(|&&(_, is_pos)| is_pos).count();
    let negative_count = samples.len().saturating_sub(positive_count);
    if positive_count == 0 || negative_count == 0 {
        return None;
    }

    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut rank_sum_pos = 0.0f64;
    let mut tie_correction_sum = 0.0f64;
    let mut idx = 0usize;
    while idx < sorted.len() {
        let mut end = idx + 1;
        while end < sorted.len() && sorted[end].0.total_cmp(&sorted[idx].0).is_eq() {
            end += 1;
        }
        let tie_len = (end - idx) as f64;
        let mid_rank = ((idx + 1) + end) as f64 * 0.5;
        for &(_, is_pos) in &sorted[idx..end] {
            if is_pos {
                rank_sum_pos += mid_rank;
            }
        }
        if end - idx > 1 {
            tie_correction_sum += tie_len * tie_len * tie_len - tie_len;
        }
        idx = end;
    }

    let n1 = positive_count as f64;
    let n0 = negative_count as f64;
    let n = n0 + n1;
    let u = (rank_sum_pos - n1 * (n1 + 1.0) * 0.5).clamp(0.0, n0 * n1);
    let auroc = (u / (n0 * n1)).clamp(0.0, 1.0);

    let mean_u = 0.5 * n0 * n1;
    let var_u = if n > 1.0 {
        (n0 * n1 / 12.0) * ((n + 1.0) - tie_correction_sum / (n * (n - 1.0)))
    } else {
        0.0
    };
    let p_value = if var_u <= 0.0 || !var_u.is_finite() {
        1.0
    } else {
        let z = (u - mean_u - 0.5) / var_u.sqrt();
        normal_upper_tail(z)
    };

    Some(AurocResult {
        auroc,
        mann_whitney_u: u,
        p_value,
        positive_count,
        negative_count,
    })
}

/// Compute exact 105-permutation log-likelihood `ln(q[true_perm_idx])` (floored at `1e-12`)
/// and multi-class Brier score `sum_pi (q[pi] - I[pi == true_perm_idx])^2` in `[0, 2]`.
///
/// Defensively normalizes `probs` over positive finite entries (falling back to uniform `1/105`
/// if non-positive) so the result is always a valid proper scoring rule evaluation.
pub fn perm_105_log_likelihood_and_brier(
    probs: &[f64; ROLE_PERM_COUNT],
    true_perm_idx: usize,
) -> (f64, f64) {
    assert!(
        true_perm_idx < ROLE_PERM_COUNT,
        "true_perm_idx {true_perm_idx} out of bounds for {ROLE_PERM_COUNT}"
    );
    let mut sum = 0.0f64;
    for &p in probs {
        if p.is_finite() && p > 0.0 {
            sum += p;
        }
    }

    let mut q = [0.0f64; ROLE_PERM_COUNT];
    if sum > 0.0 && sum.is_finite() {
        let inv = 1.0 / sum;
        for (dst, &src) in q.iter_mut().zip(probs.iter()) {
            *dst = if src.is_finite() && src > 0.0 {
                src * inv
            } else {
                0.0
            };
        }
    } else {
        q.fill(1.0 / (ROLE_PERM_COUNT as f64));
    }

    let p_true = q[true_perm_idx];
    let log_likelihood = p_true.max(LOG_PROB_FLOOR).ln();
    let sum_sq: f64 = q.iter().map(|&p| p * p).sum();
    let brier = (1.0 - 2.0 * p_true + sum_sq).clamp(0.0, 2.0);
    (log_likelihood, brier)
}

/// Exact one-sided paired McNemar / binomial sign test p-value testing `H1: candidate > baseline`
/// given discordant pair counts `n10` (only Candidate won) and `n01` (only Baseline won):
///
/// `p = P(Binomial(n10 + n01, 0.5) >= n10)` (or `1.0` when `n10 + n01 == 0`).
pub fn exact_mcnemar_one_sided_p(n10: usize, n01: usize) -> f64 {
    let discordant = n10.saturating_add(n01);
    if discordant == 0 {
        return 1.0;
    }
    exact_binomial_upper_tail_p(n10, discordant, 0.5)
}

/// Two-sided 95% Wilson score confidence interval for a binomial proportion (in percentage `0.0..=100.0`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WilsonInterval {
    pub low_pct: f64,
    pub high_pct: f64,
}

/// Compute the two-sided 95% Wilson score confidence interval for `successes / trials`
/// returned as percentages in `0.0..=100.0`. Returns `(0.0, 0.0)` when `trials == 0`.
pub fn wilson_ci_95(successes: usize, trials: usize) -> WilsonInterval {
    if trials == 0 {
        return WilsonInterval {
            low_pct: 0.0,
            high_pct: 0.0,
        };
    }
    const Z_95: f64 = 1.959_963_984_540_054;
    let n = trials as f64;
    let p = (successes.min(trials) as f64) / n;
    let z2 = Z_95 * Z_95;
    let denom = 1.0 + z2 / n;
    let center = (p + z2 / (2.0 * n)) / denom;
    let half = (Z_95 / denom) * ((p * (1.0 - p) / n) + z2 / (4.0 * n * n)).sqrt();
    let low_pct = if successes == 0 {
        0.0
    } else {
        (center - half).clamp(0.0, 1.0) * 100.0
    };
    let high_pct = if successes >= trials {
        100.0
    } else {
        (center + half).clamp(0.0, 1.0) * 100.0
    };
    WilsonInterval { low_pct, high_pct }
}

/// Exact one-sided paired McNemar regression p-value testing `H1: baseline > candidate`
/// (i.e. Candidate regressed relative to Baseline):
///
/// `p_reg = P(Binomial(n10 + n01, 0.5) >= n01) = exact_mcnemar_one_sided_p(n01, n10)`.
pub fn exact_mcnemar_regression_p(n10: usize, n01: usize) -> f64 {
    exact_mcnemar_one_sided_p(n01, n10)
}
