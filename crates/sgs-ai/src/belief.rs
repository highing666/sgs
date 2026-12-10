//! Exact 105-dimensional joint Bayesian `Role` filter, analytic counterfactual Inverse Planning,
//! 7-factor `HandNegEvidence` tracking, and pluggable `BeliefUpdater` seam (ADR-0006, spec 03 §4, §5.4).

use sgs_core::{
    CardColor, CardKind, EquipSlot, GameRng, GeneralId, HandNegEvidence, MIN_NEG_EVIDENCE_WEIGHT,
    Phase, Rank, RespondReason, Role, SEAT_COUNT, Seat, SkillId, SpecialPileKind, Suit, ViewEvent,
    Zone, card_def,
};

use crate::draft::role_prior_multipliers;
use crate::eval::general_has_skill;
use crate::evaluator::{
    GeneralArchetype, effective_hp_value, general_archetype_profile, is_renegade_phase_b,
    lord_danger_score, static_equip_value, unused_limited_skill,
};
use crate::observed::{JudgeSource, PendingSkill, PublicBoardShadow, PublicSeatShadow};
use crate::weights::EvalWeights;

/// Bundled per-event update context eliminating repeated `(shadow, belief, weights)` data clumps.
struct BeliefCtx<'a> {
    shadow: &'a PublicBoardShadow,
    belief: &'a mut BeliefState,
    weights: &'a EvalWeights,
}

/// Exact number of legal hidden `Role` permutations across the 7 non-`Lord` seats:
/// `7! / (2! * 4! * 1!) = 105` (`2 Loyalist, 4 Rebel, 1 Renegade`).
pub const ROLE_PERM_COUNT: usize = 105;

/// Compile-time table of all 105 exact legal hidden `Role` assignments for `Seat(1)..=Seat(7)`.
pub const ROLE_PERMS: [[Role; 7]; ROLE_PERM_COUNT] = generate_role_perms();

/// Exact 160-card OL Classic Junzheng deck prevalences for `ResponsePassed` holding marginalization.
const DECK_SIZE: f64 = 160.0;
const P_SINGLE_PEACH: f64 = 12.0 / DECK_SIZE;
const P_SINGLE_JINK: f64 = 24.0 / DECK_SIZE;
const P_SINGLE_NULLIFY: f64 = 7.0 / DECK_SIZE;
const P_SINGLE_SLASH: f64 = 44.0 / DECK_SIZE;

const fn generate_role_perms() -> [[Role; 7]; ROLE_PERM_COUNT] {
    let mut perms = [[Role::Rebel; 7]; ROLE_PERM_COUNT];
    let mut count = 0usize;

    // Pick 1 seat index `ren` in 0..7 for Renegade, then 2 distinct indices `l1 < l2` (both != ren)
    // for the 2 Loyalists; the remaining 4 indices are Rebels.
    let mut ren = 0usize;
    while ren < 7 {
        let mut l1 = 0usize;
        while l1 < 7 {
            if l1 != ren {
                let mut l2 = l1 + 1;
                while l2 < 7 {
                    if l2 != ren {
                        let mut row = [Role::Rebel; 7];
                        row[ren] = Role::Renegade;
                        row[l1] = Role::Loyalist;
                        row[l2] = Role::Loyalist;
                        perms[count] = row;
                        count += 1;
                    }
                    l2 += 1;
                }
            }
            l1 += 1;
        }
        ren += 1;
    }

    assert!(count == ROLE_PERM_COUNT);
    perms
}

/// Canonical column index `[Lord, Loyalist, Rebel, Renegade]`.
#[inline]
pub const fn role_index(role: Role) -> usize {
    match role {
        Role::Lord => 0,
        Role::Loyalist => 1,
        Role::Rebel => 2,
        Role::Renegade => 3,
    }
}

/// Role assigned to `seat` under permutation index `perm_idx` (`0..105`).
#[inline]
pub const fn perm_role(perm_idx: usize, seat: Seat) -> Role {
    if seat.0 == 0 {
        Role::Lord
    } else {
        ROLE_PERMS[perm_idx][(seat.0 - 1) as usize]
    }
}

/// Full 8-seat `[Role; 8]` array for permutation index `perm_idx`.
#[inline]
pub const fn perm_full_roles(perm_idx: usize) -> [Role; SEAT_COUNT as usize] {
    let p = ROLE_PERMS[perm_idx];
    [Role::Lord, p[0], p[1], p[2], p[3], p[4], p[5], p[6]]
}

/// Pure public belief state maintained per `AiSeat` (105-dim joint `Role` distribution +
/// 7-factor `HandNegEvidence`). Never bakes in the observer's private `my_role`.
#[derive(Clone, Debug, PartialEq)]
pub struct BeliefState {
    pub public_belief: [f64; ROLE_PERM_COUNT],
    pub hand_evidence: HandNegEvidence,
}

impl Default for BeliefState {
    fn default() -> Self {
        Self::new()
    }
}

impl BeliefState {
    pub fn new() -> Self {
        Self {
            public_belief: [1.0 / (ROLE_PERM_COUNT as f64); ROLE_PERM_COUNT],
            hand_evidence: HandNegEvidence::neutral(),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Normalize `public_belief` to sum to `1.0`. Returns `false` if total weight was non-positive.
    pub fn normalize(&mut self) -> bool {
        let mut sum = 0.0f64;
        for &w in &self.public_belief {
            if w.is_finite() && w > 0.0 {
                sum += w;
            }
        }
        if sum <= 0.0 || !sum.is_finite() {
            return false;
        }
        let inv = 1.0 / sum;
        for w in &mut self.public_belief {
            *w = if w.is_finite() && *w > 0.0 {
                *w * inv
            } else {
                0.0
            };
        }
        true
    }

    /// Compute normalized per-`Seat` `Role` marginals (`[[Lord, Loyalist, Rebel, Renegade]; 8]`)
    /// applying the observer's private `(viewer_seat, my_role)` mask strictly on read.
    pub fn role_marginals(
        &self,
        viewer_seat: Seat,
        my_role: Role,
    ) -> [[f64; 4]; SEAT_COUNT as usize] {
        self.role_marginals_with_revealed(viewer_seat, my_role, [None; SEAT_COUNT as usize])
    }

    /// Compute normalized per-`Seat` `Role` marginals intersecting `public_belief` with
    /// `(viewer_seat, my_role)` and any additionally known publicly revealed `Role`s.
    pub fn role_marginals_with_revealed(
        &self,
        viewer_seat: Seat,
        my_role: Role,
        extra_revealed: [Option<Role>; SEAT_COUNT as usize],
    ) -> [[f64; 4]; SEAT_COUNT as usize] {
        let mut masked = [0.0f64; ROLE_PERM_COUNT];
        let mut sum = 0.0f64;

        for (pi, &w) in self.public_belief.iter().enumerate() {
            if w <= 0.0 || !w.is_finite() {
                continue;
            }
            if !perm_matches_constraints(pi, viewer_seat, my_role, extra_revealed) {
                continue;
            }
            masked[pi] = w;
            sum += w;
        }

        // Graceful fallback if synthetic/degenerate scenario had 0 mass under constraints.
        if sum <= 0.0 {
            for (pi, slot) in masked.iter_mut().enumerate() {
                if perm_matches_constraints(pi, viewer_seat, my_role, extra_revealed) {
                    *slot = 1.0;
                    sum += 1.0;
                }
            }
        }
        if sum <= 0.0 {
            for (pi, slot) in masked.iter_mut().enumerate() {
                if viewer_seat == Seat::LORD || perm_role(pi, viewer_seat) == my_role {
                    *slot = 1.0;
                    sum += 1.0;
                }
            }
        }
        if sum <= 0.0 {
            masked.fill(1.0);
            sum = ROLE_PERM_COUNT as f64;
        }

        let inv = 1.0 / sum;
        let mut marginals = [[0.0f64; 4]; SEAT_COUNT as usize];
        marginals[0][0] = 1.0;

        for (pi, &w) in masked.iter().enumerate() {
            if w <= 0.0 {
                continue;
            }
            let p = w * inv;
            let perm = ROLE_PERMS[pi];
            for s in 1..usize::from(SEAT_COUNT) {
                marginals[s][role_index(perm[s - 1])] += p;
            }
        }
        marginals
    }

    /// Sample a valid 8-seat `[Role; 8]` assignment from `public_belief` masked by
    /// `(viewer_seat, my_role)` using deterministic `GameRng`.
    pub fn sample_roles(
        &self,
        viewer_seat: Seat,
        my_role: Role,
        rng: &mut GameRng,
    ) -> [Role; SEAT_COUNT as usize] {
        self.sample_roles_with_revealed(viewer_seat, my_role, [None; SEAT_COUNT as usize], rng)
    }

    /// Sample a valid 8-seat `[Role; 8]` assignment from `public_belief` masked by
    /// `(viewer_seat, my_role)` and any publicly revealed `Role`s using deterministic `GameRng`.
    pub fn sample_roles_with_revealed(
        &self,
        viewer_seat: Seat,
        my_role: Role,
        extra_revealed: [Option<Role>; SEAT_COUNT as usize],
        rng: &mut GameRng,
    ) -> [Role; SEAT_COUNT as usize] {
        let mut masked = [0.0f64; ROLE_PERM_COUNT];
        let mut sum = 0.0f64;
        for (pi, &w) in self.public_belief.iter().enumerate() {
            if w <= 0.0 || !w.is_finite() {
                continue;
            }
            if !perm_matches_constraints(pi, viewer_seat, my_role, extra_revealed) {
                continue;
            }
            masked[pi] = w;
            sum += w;
        }

        if sum <= 0.0 {
            return sample_uniform_roles(viewer_seat, my_role, extra_revealed, rng);
        }

        let unit = ((rng.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
        let target = unit * sum;
        let mut acc = 0.0f64;
        let mut chosen = 0usize;
        for (pi, &w) in masked.iter().enumerate() {
            if w <= 0.0 {
                continue;
            }
            chosen = pi;
            acc += w;
            if acc > target {
                break;
            }
        }
        perm_full_roles(chosen)
    }
}

/// Sample a valid 8-seat `[Role; 8]` assignment uniformly over all legal hidden permutations
/// consistent with `(viewer_seat, my_role)` and publicly `revealed_roles` (for `NoBeliefSearch`).
pub fn sample_uniform_roles(
    viewer_seat: Seat,
    my_role: Role,
    revealed_roles: [Option<Role>; SEAT_COUNT as usize],
    rng: &mut GameRng,
) -> [Role; SEAT_COUNT as usize] {
    let mut valid = [0usize; ROLE_PERM_COUNT];
    let mut count = 0usize;
    for pi in 0..ROLE_PERM_COUNT {
        if perm_matches_constraints(pi, viewer_seat, my_role, revealed_roles) {
            valid[count] = pi;
            count += 1;
        }
    }
    if count == 0 {
        // Fallback: satisfy viewer's own role only.
        for pi in 0..ROLE_PERM_COUNT {
            if viewer_seat == Seat::LORD || perm_role(pi, viewer_seat) == my_role {
                valid[count] = pi;
                count += 1;
            }
        }
    }
    if count == 0 {
        return perm_full_roles(rng.gen_range(ROLE_PERM_COUNT));
    }
    let pick = valid[rng.gen_range(count)];
    perm_full_roles(pick)
}

#[inline]
fn perm_matches_constraints(
    perm_idx: usize,
    viewer_seat: Seat,
    my_role: Role,
    revealed_roles: [Option<Role>; SEAT_COUNT as usize],
) -> bool {
    if viewer_seat != Seat::LORD && perm_role(perm_idx, viewer_seat) != my_role {
        return false;
    }
    for (s, maybe_role) in revealed_roles.iter().enumerate().skip(1) {
        if let Some(r) = *maybe_role
            && perm_role(perm_idx, Seat(s as u8)) != r
        {
            return false;
        }
    }
    true
}

/// Pluggable belief-filtering seam consuming purely public `ViewEvent`s over [`PublicBoardShadow`]
/// to update the 105-dim joint `public_belief` and 7-factor `HandNegEvidence` (ADR-0006, spec 03 §4).
pub trait BeliefUpdater: Send + Sync {
    fn on_event(
        &mut self,
        shadow: &PublicBoardShadow,
        event: &ViewEvent,
        belief: &mut BeliefState,
        weights: &EvalWeights,
    );

    fn reset(&mut self) {}
}

/// Zero-overhead no-op [`BeliefUpdater`] leaving `BeliefState` untouched (for ablation/tests).
#[derive(Copy, Clone, Debug, Default)]
pub struct NoopBeliefUpdater;

impl BeliefUpdater for NoopBeliefUpdater {
    #[inline]
    fn on_event(
        &mut self,
        _shadow: &PublicBoardShadow,
        _event: &ViewEvent,
        _belief: &mut BeliefState,
        _weights: &EvalWeights,
    ) {
    }
}

/// Stack-allocated immediate analytic outcome for one counterfactual action `a' in A_ref`.
#[derive(Copy, Clone, Debug, Default)]
struct Counterfactual {
    delta_s: [f32; SEAT_COUNT as usize],
    lord_hp_delta: i8,
    kill_seat: Option<Seat>,
}

/// Fixed-capacity stack container for counterfactual candidates (zero heap allocations).
struct CounterfactualSet {
    items: [Counterfactual; 16],
    len: usize,
    obs_idx: usize,
}

impl CounterfactualSet {
    fn new() -> Self {
        Self {
            items: [Counterfactual::default(); 16],
            len: 0,
            obs_idx: 0,
        }
    }

    fn push(&mut self, cf: Counterfactual) -> Option<usize> {
        if self.len >= self.items.len() {
            return None;
        }
        let idx = self.len;
        self.items[idx] = cf;
        self.len += 1;
        Some(idx)
    }

    fn push_pass(&mut self) -> Option<usize> {
        self.push(Counterfactual::default())
    }
}

/// Default 105-dimensional joint Inverse-Planning Bayesian `Role` filter + 7-factor
/// `HandNegEvidence` tracker (spec 03 §4 & §5.4).
#[derive(Clone, Debug, Default)]
pub struct BayesianBeliefUpdater;

impl BayesianBeliefUpdater {
    pub const fn new() -> Self {
        Self
    }

    fn apply_generals_prior(
        &self,
        generals: &[GeneralId; SEAT_COUNT as usize],
        belief: &mut BeliefState,
        weights: &EvalWeights,
    ) {
        let lord_gen = Some(generals[0]);
        let mut seat_mults = [[1.0f64; 3]; 7];
        for s in 1..usize::from(SEAT_COUNT) {
            let m = role_prior_multipliers(
                Seat(s as u8),
                generals[s],
                lord_gen,
                weights.prior_clamp_min,
                weights.prior_clamp_max,
            );
            seat_mults[s - 1] = [f64::from(m[0]), f64::from(m[1]), f64::from(m[2])];
        }

        for (pi, slot) in belief.public_belief.iter_mut().enumerate() {
            let perm = ROLE_PERMS[pi];
            let mut w = 1.0f64;
            for s in 0..7 {
                let col = match perm[s] {
                    Role::Loyalist => 0,
                    Role::Rebel => 1,
                    Role::Renegade => 2,
                    Role::Lord => continue,
                };
                w *= seat_mults[s][col];
            }
            *slot = w;
        }
        if !belief.normalize() {
            belief.public_belief.fill(1.0 / (ROLE_PERM_COUNT as f64));
        }
    }

    fn apply_hard_death_deduction(
        &self,
        shadow: &PublicBoardShadow,
        seat: Seat,
        role: Role,
        belief: &mut BeliefState,
    ) {
        if seat == Seat::LORD {
            belief.hand_evidence.seats[seat.index()].reset();
            return;
        }
        belief.hand_evidence.seats[seat.index()].reset();
        for (pi, w) in belief.public_belief.iter_mut().enumerate() {
            if perm_role(pi, seat) != role {
                *w = 0.0;
            }
        }
        if !belief.normalize() {
            let mut revealed = [None; SEAT_COUNT as usize];
            for (s, slot) in revealed.iter_mut().enumerate() {
                *slot = shadow.seat(Seat(s as u8)).revealed_role;
            }
            revealed[seat.index()] = Some(role);
            for (pi, w) in belief.public_belief.iter_mut().enumerate() {
                let ok = (1..usize::from(SEAT_COUNT))
                    .all(|s| revealed[s].is_none_or(|r| perm_role(pi, Seat(s as u8)) == r));
                *w = if ok { 1.0 } else { 0.0 };
            }
            let _ = belief.normalize();
        }
    }

    fn on_card_used(
        &self,
        ctx: &mut BeliefCtx<'_>,
        seat: Seat,
        kind: CardKind,
        cards: &[sgs_core::CardId],
        targets: &[Seat],
    ) {
        let shadow = ctx.shadow;
        let weights = ctx.weights;
        // Lijian forces a virtual Duel (`cards.is_empty()`): attribute to Diao Chan, NOT the forced duel user!
        if let Some(PendingSkill::Lijian { actor }) = shadow.pending_skill()
            && kind == CardKind::Duel
            && cards.is_empty()
            && let Some(&defender) = targets.first()
        {
            self.infer_lijian(ctx, actor, defender, seat);
            return;
        }

        if seat == Seat::LORD {
            return;
        }

        let card_cost = avg_card_value(weights);

        match kind {
            CardKind::Slash | CardKind::FireSlash | CardKind::ThunderSlash => {
                let Some(&obs_target) = targets.first() else {
                    return;
                };
                if obs_target == seat {
                    return;
                }
                let mut set = CounterfactualSet::new();
                let mut found_obs = false;
                for s in 0..SEAT_COUNT {
                    let t = Seat(s);
                    if t == seat || !shadow.seat(t).alive {
                        continue;
                    }
                    // Restrict counterfactuals to publicly reachable seats (always including `obs_target`).
                    if t != obs_target
                        && !shadow.in_attack_range(seat, t)
                        && shadow.generals_revealed()
                    {
                        continue;
                    }
                    let dmg = if kind == CardKind::FireSlash
                        && shadow
                            .seat(t)
                            .equip(EquipSlot::Armor)
                            .is_some_and(|cid| card_def(cid).kind == CardKind::VineArmor)
                    {
                        2
                    } else {
                        1
                    };
                    let cf = damage_counterfactual(shadow, seat, t, dmg, card_cost, weights);
                    if let Some(idx) = set.push(cf)
                        && t == obs_target
                    {
                        set.obs_idx = idx;
                        found_obs = true;
                    }
                }
                if found_obs {
                    let _ = set.push_pass();
                    update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
                }
            }
            CardKind::Duel => {
                let Some(&obs_target) = targets.first() else {
                    return;
                };
                if obs_target == seat {
                    return;
                }
                let mut set = CounterfactualSet::new();
                let mut found_obs = false;
                for s in 0..SEAT_COUNT {
                    let t = Seat(s);
                    if t == seat || !shadow.seat(t).alive {
                        continue;
                    }
                    let mut cf =
                        damage_counterfactual(shadow, seat, t, 1, card_cost * 1.1, weights);
                    // Slight backfire risk if target holds many cards.
                    if shadow.seat(t).hand_count >= 4 {
                        cf.delta_s[seat.index()] -= 0.25;
                    }
                    if let Some(idx) = set.push(cf)
                        && t == obs_target
                    {
                        set.obs_idx = idx;
                        found_obs = true;
                    }
                }
                if found_obs {
                    let _ = set.push_pass();
                    update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
                }
            }
            CardKind::FireAttack => {
                let Some(&obs_target) = targets.first() else {
                    return;
                };
                if obs_target == seat {
                    return;
                }
                let mut set = CounterfactualSet::new();
                let mut found_obs = false;
                for s in 0..SEAT_COUNT {
                    let t = Seat(s);
                    if t == seat || !shadow.seat(t).alive {
                        continue;
                    }
                    if t != obs_target
                        && shadow.seat(t).hand_count == 0
                        && shadow.generals_revealed()
                    {
                        continue;
                    }
                    let dmg = if shadow
                        .seat(t)
                        .equip(EquipSlot::Armor)
                        .is_some_and(|cid| card_def(cid).kind == CardKind::VineArmor)
                    {
                        2
                    } else {
                        1
                    };
                    let cf = damage_counterfactual(shadow, seat, t, dmg, card_cost * 1.35, weights);
                    if let Some(idx) = set.push(cf)
                        && t == obs_target
                    {
                        set.obs_idx = idx;
                        found_obs = true;
                    }
                }
                if found_obs {
                    let _ = set.push_pass();
                    update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
                }
            }
            CardKind::Snatch => {
                let Some(&obs_target) = targets.first() else {
                    return;
                };
                if obs_target == seat {
                    return;
                }
                // If target has a Judge Zone card, defer to `CardsMoved` via `pending_disrupt`
                // so snatching an ally's delayed trick is recognized as HELPFUL!
                if !shadow.seat(obs_target).judge_zone.is_empty() {
                    return;
                }
                self.infer_single_target_disrupt(
                    ctx,
                    seat,
                    obs_target,
                    1.25 * card_cost,
                    -0.35 * card_cost,
                );
            }
            CardKind::Dismantlement => {
                let Some(&obs_target) = targets.first() else {
                    return;
                };
                if obs_target == seat {
                    return;
                }
                // If target has a JudgeZone card (e.g. Indulgence), wait for `CardsMoved`
                // so removing an ally's Indulgence is recognized as HELPFUL rather than hostile!
                if !shadow.seat(obs_target).judge_zone.is_empty() {
                    return;
                }
                self.infer_single_target_disrupt(
                    ctx,
                    seat,
                    obs_target,
                    1.15 * card_cost,
                    card_cost,
                );
            }
            CardKind::Nullification => {
                let Some(active) = shadow.active_trick() else {
                    return;
                };
                let Some(target) = active.current_target() else {
                    return;
                };
                if target == seat {
                    return;
                }
                let trick_delta =
                    trick_impact_on_target(shadow.seat(target), active.trick_kind, weights);
                if trick_delta.abs() < 1e-4 {
                    return;
                }
                let delta = if active.nullify_chain_effective {
                    -trick_delta
                } else {
                    trick_delta
                };
                let mut set = CounterfactualSet::new();
                let mut nullify = Counterfactual::default();
                nullify.delta_s[target.index()] = delta;
                nullify.delta_s[seat.index()] = -1.10 * card_cost;
                if target == Seat::LORD && trick_delta < 0.0 && shadow.seat(Seat::LORD).hp <= 2 {
                    nullify.lord_hp_delta = if delta > 0.0 { 1 } else { -1 };
                }
                set.obs_idx = set.push(nullify).unwrap_or(0);
                let _ = set.push_pass();
                update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
            }
            CardKind::Indulgence => {
                let Some(&obs_target) = targets.first() else {
                    return;
                };
                if obs_target == seat {
                    return;
                }
                let mut set = CounterfactualSet::new();
                let mut found_obs = false;
                for s in 0..SEAT_COUNT {
                    let t = Seat(s);
                    if t == seat || !shadow.seat(t).alive {
                        continue;
                    }
                    if t != obs_target && shadow.seat(t).has_judge_kind(CardKind::Indulgence) {
                        continue;
                    }
                    let mut cf = Counterfactual::default();
                    let pen = weights.judge_indulgence_penalty
                        + weights.judge_indulgence_strength_scale
                            * (shadow.seat(t).hand_count.min(6) as f32);
                    cf.delta_s[t.index()] = -pen;
                    cf.delta_s[seat.index()] = -card_cost;
                    if let Some(idx) = set.push(cf)
                        && t == obs_target
                    {
                        set.obs_idx = idx;
                        found_obs = true;
                    }
                }
                if found_obs {
                    let _ = set.push_pass();
                    update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
                }
            }
            CardKind::SupplyShortage => {
                let Some(&obs_target) = targets.first() else {
                    return;
                };
                if obs_target == seat {
                    return;
                }
                let mut set = CounterfactualSet::new();
                let mut found_obs = false;
                for s in 0..SEAT_COUNT {
                    let t = Seat(s);
                    if t == seat || !shadow.seat(t).alive {
                        continue;
                    }
                    if t != obs_target && shadow.seat(t).has_judge_kind(CardKind::SupplyShortage) {
                        continue;
                    }
                    let mut cf = Counterfactual::default();
                    cf.delta_s[t.index()] = -weights.judge_shortage_penalty;
                    cf.delta_s[seat.index()] = -card_cost;
                    if let Some(idx) = set.push(cf)
                        && t == obs_target
                    {
                        set.obs_idx = idx;
                        found_obs = true;
                    }
                }
                if found_obs {
                    let _ = set.push_pass();
                    update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
                }
            }
            CardKind::Collateral => {
                let Some(&weapon_holder) = targets.first() else {
                    return;
                };
                if weapon_holder == seat {
                    return;
                }
                let slash_target = targets.get(1).copied();
                let mut set = CounterfactualSet::new();
                let mut obs = Counterfactual::default();
                obs.delta_s[weapon_holder.index()] = -0.95 * card_cost;
                if let Some(st) = slash_target
                    && st != seat
                {
                    obs.delta_s[st.index()] += 0.6 * hp_damage_delta(shadow.seat(st), 1, weights);
                    if st == Seat::LORD {
                        obs.lord_hp_delta = -1;
                    }
                }
                obs.delta_s[seat.index()] = -0.4 * card_cost;
                set.obs_idx = set.push(obs).unwrap_or(0);
                let _ = set.push_pass();
                update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
            }
            CardKind::Peach => {
                // Healing another seat (e.g. dying Peach save) is a very strong ally/Lord-support signal.
                let Some(&obs_target) = targets.first() else {
                    return;
                };
                if obs_target == seat {
                    return;
                }
                let mut set = CounterfactualSet::new();
                let mut obs = Counterfactual::default();
                obs.delta_s[obs_target.index()] =
                    hp_heal_delta(shadow.seat(obs_target), 1, weights);
                obs.delta_s[seat.index()] = -1.25 * card_cost;
                if obs_target == Seat::LORD {
                    obs.lord_hp_delta = 1;
                }
                set.obs_idx = set.push(obs).unwrap_or(0);
                let _ = set.push_pass();
                update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
            }
            CardKind::IronChain => {
                if targets.is_empty() {
                    return;
                }
                let mut set = CounterfactualSet::new();
                let mut obs = Counterfactual::default();
                for &t in targets {
                    if t == seat || !shadow.seat(t).alive {
                        continue;
                    }
                    let was_chained = shadow.seat(t).chained;
                    obs.delta_s[t.index()] += if was_chained {
                        0.75 * weights.chained_elemental_penalty
                    } else {
                        -0.75 * weights.chained_elemental_penalty
                    };
                }
                obs.delta_s[seat.index()] = -0.7 * card_cost;
                set.obs_idx = set.push(obs).unwrap_or(0);
                let _ = set.push_pass();
                update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
            }
            CardKind::SavageAssault | CardKind::ArcheryAttack => {
                let mut set = CounterfactualSet::new();
                let mut obs = Counterfactual::default();
                let is_black = cards
                    .first()
                    .is_some_and(|&cid| card_def(cid).suit.color() == CardColor::Black);
                for s in 0..SEAT_COUNT {
                    let t = Seat(s);
                    let p = shadow.seat(t);
                    if t == seat || !p.alive {
                        continue;
                    }
                    // Skip VineArmor and Weimu (Locked Skill immune to black tricks).
                    if p.equip(EquipSlot::Armor)
                        .is_some_and(|cid| card_def(cid).kind == CardKind::VineArmor)
                    {
                        continue;
                    }
                    if is_black && general_has_skill(p.general, SkillId::Weimu) {
                        continue;
                    }
                    let hit_prob = if p.hand_count == 0 {
                        0.95
                    } else if p.hand_count <= 2 {
                        0.55
                    } else {
                        0.35
                    };
                    obs.delta_s[t.index()] = hit_prob * hp_damage_delta(p, 1, weights);
                    if t == Seat::LORD && p.hp <= 2 {
                        obs.lord_hp_delta = -1;
                    }
                }
                obs.delta_s[seat.index()] = -card_cost;
                set.obs_idx = set.push(obs).unwrap_or(0);
                let _ = set.push_pass();
                update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
            }
            CardKind::PeachGarden => {
                let mut set = CounterfactualSet::new();
                let mut obs = Counterfactual::default();
                for s in 0..SEAT_COUNT {
                    let t = Seat(s);
                    let p = shadow.seat(t);
                    if !p.alive || p.hp >= p.max_hp {
                        continue;
                    }
                    obs.delta_s[t.index()] = hp_heal_delta(p, 1, weights);
                    if t == Seat::LORD {
                        obs.lord_hp_delta = 1;
                    }
                }
                obs.delta_s[seat.index()] -= card_cost;
                set.obs_idx = set.push(obs).unwrap_or(0);
                let _ = set.push_pass();
                update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
            }
            _ => {}
        }
    }

    fn on_card_responded(&self, ctx: &mut BeliefCtx<'_>, seat: Seat, kind: CardKind) {
        if seat == Seat::LORD {
            return;
        }
        let shadow = ctx.shadow;
        let weights = ctx.weights;
        let Some(chain) = shadow.pending_lord_chain() else {
            return;
        };
        if seat == chain.lord {
            return;
        }
        let card_cost = avg_card_value(weights);
        match chain.skill_id {
            SkillId::Hujia if kind == CardKind::Jink => {
                let mut set = CounterfactualSet::new();
                let mut help = Counterfactual::default();
                help.delta_s[chain.lord.index()] =
                    -hp_damage_delta(shadow.seat(chain.lord), 1, weights);
                help.delta_s[seat.index()] = -card_cost;
                if chain.lord == Seat::LORD {
                    help.lord_hp_delta = 1;
                }
                set.obs_idx = set.push(help).unwrap_or(0);
                let _ = set.push_pass();
                update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
            }
            SkillId::Jijiang if kind.is_slash() => {
                let mut set = CounterfactualSet::new();
                let mut help = Counterfactual::default();
                help.delta_s[chain.lord.index()] = 1.35 * card_cost;
                help.delta_s[seat.index()] = -card_cost;
                set.obs_idx = set.push(help).unwrap_or(0);
                let _ = set.push_pass();
                update_from_counterfactuals(shadow, seat, &set, None, ctx.belief, weights);
            }
            _ => {}
        }
    }

    fn on_response_passed(
        &self,
        ctx: &mut BeliefCtx<'_>,
        seat: Seat,
        reason: RespondReason,
        target_seat: Option<Seat>,
        trick_kind: Option<CardKind>,
    ) {
        if seat == Seat::LORD {
            return;
        }
        let shadow = ctx.shadow;
        let weights = ctx.weights;
        let hand_count = shadow.seat(seat).hand_count;
        let ev = ctx.belief.hand_evidence.seats[seat.index()];
        let card_cost = avg_card_value(weights);

        match reason {
            RespondReason::Dying => {
                let Some(target) = target_seat else {
                    return;
                };
                if target == seat {
                    return;
                }
                let p_hold = hold_probability(hand_count, P_SINGLE_PEACH, f64::from(ev.peach));
                if p_hold <= 0.0 {
                    return;
                }
                let mut set = CounterfactualSet::new();
                let mut save = Counterfactual::default();
                save.delta_s[target.index()] = hp_heal_delta(shadow.seat(target), 1, weights);
                save.delta_s[seat.index()] = -1.25 * card_cost;
                if target == Seat::LORD {
                    save.lord_hp_delta = 1;
                }
                let _ = set.push(save);
                set.obs_idx = set.push_pass().unwrap_or(1);
                update_from_counterfactuals(shadow, seat, &set, Some(p_hold), ctx.belief, weights);
            }
            RespondReason::Nullification => {
                let Some(target) = target_seat else {
                    return;
                };
                let Some(kind) = trick_kind else {
                    return;
                };
                let trick_delta = trick_impact_on_target(shadow.seat(target), kind, weights);
                if trick_delta.abs() < 1e-4 {
                    return;
                }
                let currently_effective = shadow.active_trick_nullify_effective_for(target, kind);
                let delta = if currently_effective {
                    -trick_delta
                } else {
                    trick_delta
                };
                // Passing Nullification when playing it would have HELPED self reveals card absence, not role.
                if target == seat && delta > 0.0 {
                    return;
                }
                let p_hold = hold_probability(hand_count, P_SINGLE_NULLIFY, f64::from(ev.nullify));
                if p_hold <= 0.0 {
                    return;
                }
                let mut set = CounterfactualSet::new();
                let mut nullify = Counterfactual::default();
                nullify.delta_s[target.index()] = delta;
                nullify.delta_s[seat.index()] = -1.10 * card_cost;
                if target == Seat::LORD && trick_delta < 0.0 && shadow.seat(Seat::LORD).hp <= 2 {
                    nullify.lord_hp_delta = if delta > 0.0 { 1 } else { -1 };
                }
                let _ = set.push(nullify);
                set.obs_idx = set.push_pass().unwrap_or(1);
                update_from_counterfactuals(shadow, seat, &set, Some(p_hold), ctx.belief, weights);
            }
            RespondReason::Hujia => {
                let target = target_seat.unwrap_or(Seat::LORD);
                let p_hold = hold_probability(hand_count, P_SINGLE_JINK, f64::from(ev.jink));
                if p_hold <= 0.0 {
                    return;
                }
                let mut set = CounterfactualSet::new();
                let mut help = Counterfactual::default();
                help.delta_s[target.index()] = -hp_damage_delta(shadow.seat(target), 1, weights);
                help.delta_s[seat.index()] = -card_cost;
                if target == Seat::LORD {
                    help.lord_hp_delta = 1;
                }
                let _ = set.push(help);
                set.obs_idx = set.push_pass().unwrap_or(1);
                update_from_counterfactuals(shadow, seat, &set, Some(p_hold), ctx.belief, weights);
            }
            RespondReason::Jijiang => {
                let target = target_seat.unwrap_or(Seat::LORD);
                let p_hold = hold_probability(hand_count, P_SINGLE_SLASH, f64::from(ev.offense));
                if p_hold <= 0.0 {
                    return;
                }
                let mut set = CounterfactualSet::new();
                let mut help = Counterfactual::default();
                help.delta_s[target.index()] = 1.35 * card_cost;
                help.delta_s[seat.index()] = -card_cost;
                let _ = set.push(help);
                set.obs_idx = set.push_pass().unwrap_or(1);
                update_from_counterfactuals(shadow, seat, &set, Some(p_hold), ctx.belief, weights);
            }
            RespondReason::Songwei => {
                // Songwei requires ZERO hand cards (pure voluntary Lord draw on black Judge): p_hold = 1.0!
                let target = target_seat.unwrap_or(Seat::LORD);
                let mut set = CounterfactualSet::new();
                let mut help = Counterfactual::default();
                help.delta_s[target.index()] = 1.25 * card_cost;
                let _ = set.push(help);
                set.obs_idx = set.push_pass().unwrap_or(1);
                update_from_counterfactuals(shadow, seat, &set, Some(1.0), ctx.belief, weights);
            }
            _ => {}
        }
    }

    fn on_judge_retried(
        &self,
        ctx: &mut BeliefCtx<'_>,
        judge_seat: Seat,
        retrier: Seat,
        new_suit: Suit,
        new_rank: Rank,
    ) {
        if retrier == Seat::LORD || retrier == judge_seat {
            return;
        }
        let shadow = ctx.shadow;
        let weights = ctx.weights;
        let Some(aj) = shadow.active_judge() else {
            return;
        };
        let target_shadow = shadow.seat(judge_seat);
        let old_eff = judge_effect_on_target(
            aj.source,
            aj.current_suit,
            aj.current_rank,
            target_shadow,
            weights,
        );
        let new_eff = judge_effect_on_target(aj.source, new_suit, new_rank, target_shadow, weights);
        let net = new_eff - old_eff;
        if net.abs() < 0.05 {
            return;
        }
        let card_cost = avg_card_value(weights);
        let mut set = CounterfactualSet::new();
        let mut obs = Counterfactual::default();
        obs.delta_s[judge_seat.index()] = net;
        obs.delta_s[retrier.index()] = -0.65 * card_cost;
        if judge_seat == Seat::LORD
            && matches!(
                aj.source,
                JudgeSource::Lightning | JudgeSource::Leiji { .. }
            )
        {
            obs.lord_hp_delta = if net > 0.0 { 2 } else { -2 };
        }
        set.obs_idx = set.push(obs).unwrap_or(0);
        let _ = set.push_pass();
        update_from_counterfactuals(shadow, retrier, &set, None, ctx.belief, weights);
    }

    fn on_cards_moved_for_skills(
        &self,
        ctx: &mut BeliefCtx<'_>,
        card_count: u16,
        from: Zone,
        to: Zone,
    ) {
        let shadow = ctx.shadow;
        let weights = ctx.weights;
        let count = f32::from(card_count);
        let card_cost = avg_card_value(weights);

        // 1. Disambiguate Dismantlement / Qixi / Snatch when target had a Judge Zone card.
        if let Some(disrupt) = shadow.pending_disrupt()
            && disrupt.actor != Seat::LORD
            && from.owner() == Some(disrupt.target)
        {
            match from {
                Zone::JudgeZone(_) => {
                    // Removing a delayed trick from target's Judge Zone is HELPFUL!
                    let mut set = CounterfactualSet::new();
                    let mut obs = Counterfactual::default();
                    obs.delta_s[disrupt.target.index()] = weights.judge_indulgence_penalty;
                    obs.delta_s[disrupt.actor.index()] =
                        if disrupt.is_snatch { 0.0 } else { -card_cost };
                    set.obs_idx = set.push(obs).unwrap_or(0);
                    let _ = set.push_pass();
                    update_from_counterfactuals(
                        shadow,
                        disrupt.actor,
                        &set,
                        None,
                        ctx.belief,
                        weights,
                    );
                }
                Zone::Hand(_) | Zone::EquipmentZone(_, _) => {
                    let (target_loss, actor_cost) = if disrupt.is_snatch {
                        (1.25 * card_cost, -0.35 * card_cost)
                    } else {
                        (1.15 * card_cost, card_cost)
                    };
                    self.infer_single_target_disrupt(
                        ctx,
                        disrupt.actor,
                        disrupt.target,
                        target_loss,
                        actor_cost,
                    );
                }
                _ => {}
            }
        }

        // 2. Active/triggered targeted skills resolved via `CardsMoved`.
        match shadow.pending_skill() {
            Some(
                PendingSkill::Rende { actor }
                | PendingSkill::Yiji { actor }
                | PendingSkill::Haoshi { actor }
                | PendingSkill::Huangtian { actor },
            ) if actor != Seat::LORD => {
                if from == Zone::Hand(actor)
                    && let Zone::Hand(target) = to
                    && target != actor
                {
                    let mut set = CounterfactualSet::new();
                    let mut found_obs = false;
                    let gift_val = count.min(4.0) * card_cost * 1.15;
                    for s in 0..SEAT_COUNT {
                        let t = Seat(s);
                        if t == actor || !shadow.seat(t).alive {
                            continue;
                        }
                        let mut cf = Counterfactual::default();
                        cf.delta_s[t.index()] = gift_val;
                        cf.delta_s[actor.index()] = -0.60 * gift_val;
                        if let Some(idx) = set.push(cf)
                            && t == target
                        {
                            set.obs_idx = idx;
                            found_obs = true;
                        }
                    }
                    if found_obs {
                        let _ = set.push_pass();
                        update_from_counterfactuals(shadow, actor, &set, None, ctx.belief, weights);
                    }
                }
            }
            Some(PendingSkill::Jieming { actor }) if actor != Seat::LORD => {
                if from == Zone::DrawPile
                    && let Zone::Hand(target) = to
                    && target != actor
                {
                    let mut set = CounterfactualSet::new();
                    let mut found_obs = false;
                    let gain = count.min(4.0) * card_cost * 1.10;
                    for s in 0..SEAT_COUNT {
                        let t = Seat(s);
                        if t == actor || !shadow.seat(t).alive {
                            continue;
                        }
                        let mut cf = Counterfactual::default();
                        cf.delta_s[t.index()] = gain;
                        if let Some(idx) = set.push(cf)
                            && t == target
                        {
                            set.obs_idx = idx;
                            found_obs = true;
                        }
                    }
                    if found_obs {
                        let _ = set.push_pass();
                        update_from_counterfactuals(shadow, actor, &set, None, ctx.belief, weights);
                    }
                }
            }
            Some(PendingSkill::Fankui { actor }) if actor != Seat::LORD => {
                if to == Zone::Hand(actor)
                    && let Some(target) = from.owner()
                    && target != actor
                {
                    let mut set = CounterfactualSet::new();
                    let mut obs = Counterfactual::default();
                    obs.delta_s[target.index()] = -1.15 * card_cost;
                    obs.delta_s[actor.index()] = 0.90 * card_cost;
                    set.obs_idx = set.push(obs).unwrap_or(0);
                    let _ = set.push_pass();
                    update_from_counterfactuals(shadow, actor, &set, None, ctx.belief, weights);
                }
            }
            Some(PendingSkill::GuoseRemove { actor }) if actor != Seat::LORD => {
                if let Zone::JudgeZone(target) = from
                    && to == Zone::DiscardPile
                    && target != actor
                {
                    let mut set = CounterfactualSet::new();
                    let mut obs = Counterfactual::default();
                    obs.delta_s[target.index()] = weights.judge_indulgence_penalty;
                    obs.delta_s[actor.index()] = -0.25 * card_cost;
                    set.obs_idx = set.push(obs).unwrap_or(0);
                    let _ = set.push_pass();
                    update_from_counterfactuals(shadow, actor, &set, None, ctx.belief, weights);
                }
            }
            Some(PendingSkill::Dimeng {
                actor,
                first_transfer,
            }) if actor != Seat::LORD => {
                if let (Zone::Hand(s_from), Zone::Hand(s_to)) = (from, to)
                    && s_from != s_to
                {
                    // Either single-sided swap (when s_to was empty!) or second half of 2-way swap.
                    let completed = match first_transfer {
                        None if shadow.seat(s_to).hand_count == 0 => {
                            Some((s_from, s_to, count, 0.0f32))
                        }
                        Some((a, b, a_to_b)) => Some((a, b, f32::from(a_to_b), count)),
                        None => None,
                    };
                    if let Some((a, b, a_cards, b_cards)) = completed {
                        let swing = (a_cards - b_cards) * card_cost;
                        if swing.abs() >= 0.25 {
                            let mut set = CounterfactualSet::new();
                            let mut obs = Counterfactual::default();
                            obs.delta_s[a.index()] = -swing;
                            obs.delta_s[b.index()] = swing;
                            obs.delta_s[actor.index()] = -swing.abs() * 0.50;
                            set.obs_idx = set.push(obs).unwrap_or(0);
                            // Counterfactual: reverse direction (helping the other seat) + Pass.
                            let mut rev = Counterfactual::default();
                            rev.delta_s[a.index()] = swing;
                            rev.delta_s[b.index()] = -swing;
                            rev.delta_s[actor.index()] = -swing.abs() * 0.50;
                            let _ = set.push(rev);
                            let _ = set.push_pass();
                            update_from_counterfactuals(
                                shadow, actor, &set, None, ctx.belief, weights,
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn infer_lijian(&self, ctx: &mut BeliefCtx<'_>, actor: Seat, defender: Seat, duel_user: Seat) {
        if actor == Seat::LORD || defender == duel_user {
            return;
        }
        let shadow = ctx.shadow;
        let weights = ctx.weights;
        let card_cost = avg_card_value(weights);
        let mut set = CounterfactualSet::new();
        let mut obs = Counterfactual::default();
        // Defender answers Slash first (takes majority of expected damage); duel_user also pays Slash/risk.
        obs.delta_s[defender.index()] = 0.85 * hp_damage_delta(shadow.seat(defender), 1, weights);
        obs.delta_s[duel_user.index()] =
            0.35 * hp_damage_delta(shadow.seat(duel_user), 1, weights) - 0.5 * card_cost;
        obs.delta_s[actor.index()] = -card_cost;
        if defender == Seat::LORD {
            obs.lord_hp_delta = -1;
        }
        set.obs_idx = set.push(obs).unwrap_or(0);

        // Add representative alternative pairs against other alive seats + Pass.
        for s in 0..SEAT_COUNT {
            let alt = Seat(s);
            if alt == actor || alt == defender || alt == duel_user || !shadow.seat(alt).alive {
                continue;
            }
            let mut cf = Counterfactual::default();
            cf.delta_s[alt.index()] = 0.85 * hp_damage_delta(shadow.seat(alt), 1, weights);
            cf.delta_s[duel_user.index()] =
                0.35 * hp_damage_delta(shadow.seat(duel_user), 1, weights) - 0.5 * card_cost;
            cf.delta_s[actor.index()] = -card_cost;
            if alt == Seat::LORD {
                cf.lord_hp_delta = -1;
            }
            if set.push(cf).is_none() {
                break;
            }
        }
        let _ = set.push_pass();
        update_from_counterfactuals(shadow, actor, &set, None, ctx.belief, weights);
    }

    fn update_hand_evidence_on_pass(
        &self,
        ctx: &mut BeliefCtx<'_>,
        seat: Seat,
        reason: RespondReason,
        target_seat: Option<Seat>,
        trick_kind: Option<CardKind>,
    ) {
        let shadow = ctx.shadow;
        let weights = ctx.weights;
        let p = shadow.seat(seat);
        if !p.alive || p.hand_count == 0 {
            return;
        }
        let floor = neg_floor(weights);
        match reason {
            RespondReason::Slash | RespondReason::ArcheryAttack => {
                // Healthy masochism generals may intentionally eat 1 non-lethal damage.
                let is_healthy_maso = p.hp >= 2
                    && p.general.is_some_and(|g| {
                        general_archetype_profile(g).has(GeneralArchetype::Masochism)
                    });
                let mult = if is_healthy_maso {
                    0.55
                } else {
                    weights.neg_decay_jink
                };
                decay_factor(
                    &mut ctx.belief.hand_evidence.seats[seat.index()].jink,
                    mult,
                    floor,
                );
            }
            RespondReason::Hujia => {
                if expected_same_faction_prob(ctx.belief, seat, Seat::LORD) >= 0.45 {
                    decay_factor(
                        &mut ctx.belief.hand_evidence.seats[seat.index()].jink,
                        weights.neg_decay_jink,
                        floor,
                    );
                }
            }
            RespondReason::Dying => {
                let likely_wants_save = target_seat == Some(seat)
                    || target_seat
                        .is_some_and(|t| expected_same_faction_prob(ctx.belief, seat, t) >= 0.55);
                if likely_wants_save {
                    decay_factor(
                        &mut ctx.belief.hand_evidence.seats[seat.index()].peach,
                        weights.neg_decay_peach,
                        floor,
                    );
                }
            }
            RespondReason::Nullification => {
                // Only decay `ev.nullify` when playing Nullification right now would strongly HELP `seat`
                // (respecting counter-nullification polarity!).
                let wants_nullify_for_self = target_seat == Some(seat)
                    && trick_kind.is_some_and(|k| {
                        let trick_delta = trick_impact_on_target(p, k, weights);
                        let currently_effective =
                            shadow.active_trick_nullify_effective_for(seat, k);
                        let delta = if currently_effective {
                            -trick_delta
                        } else {
                            trick_delta
                        };
                        delta > 0.5
                    });
                if wants_nullify_for_self {
                    decay_factor(
                        &mut ctx.belief.hand_evidence.seats[seat.index()].nullify,
                        weights.neg_decay_nullify,
                        floor,
                    );
                }
            }
            RespondReason::Duel
            | RespondReason::SavageAssault
            | RespondReason::Collateral
            | RespondReason::Blade
            | RespondReason::Luanwu => {
                decay_factor(
                    &mut ctx.belief.hand_evidence.seats[seat.index()].offense,
                    weights.neg_decay_offense,
                    floor,
                );
            }
            RespondReason::Jijiang => {
                if expected_same_faction_prob(ctx.belief, seat, Seat::LORD) >= 0.45 {
                    decay_factor(
                        &mut ctx.belief.hand_evidence.seats[seat.index()].offense,
                        weights.neg_decay_offense,
                        floor,
                    );
                }
            }
            RespondReason::Songwei => {}
        }
    }

    fn update_hand_evidence_on_move(
        &self,
        shadow: &PublicBoardShadow,
        card_count: u16,
        from: Zone,
        to: Zone,
        belief: &mut BeliefState,
    ) {
        let count = usize::from(card_count);
        if count == 0 {
            return;
        }
        // Linear regression toward 1.0 whenever cards enter a Hand from an unknown source.
        if let Zone::Hand(dest) = to {
            let from_unknown = match from {
                Zone::DrawPile => true,
                Zone::Hand(src) => src != dest,
                Zone::SpecialPile(_, SpecialPileKind::Qianxun) => true,
                Zone::DiscardPile
                | Zone::ProcessingZone
                | Zone::EquipmentZone(_, _)
                | Zone::JudgeZone(_)
                | Zone::SpecialPile(_, SpecialPileKind::PublicPile) => false,
            };
            if from_unknown {
                let old_len = shadow.seat(dest).hand_count;
                belief.hand_evidence.seats[dest.index()].decay_on_draw(old_len, count);
            }
        }
        // Immediate reset to 1.0 whenever a seat's Hand count reaches 0!
        if let Zone::Hand(src) = from {
            let old_len = shadow.seat(src).hand_count;
            if old_len.saturating_sub(count) == 0 {
                belief.hand_evidence.seats[src.index()].reset();
            }
        }
    }

    fn flush_failed_fire_attack(
        &self,
        shadow: &PublicBoardShadow,
        belief: &mut BeliefState,
        weights: &EvalWeights,
    ) {
        let Some(fa) = shadow.pending_fire_attack() else {
            return;
        };
        let Some(shown_suit) = fa.shown_suit else {
            return;
        };
        if shadow.seat(fa.attacker).hand_count == 0 {
            return;
        }
        let floor = neg_floor(weights);
        let seat_ev = &mut belief.hand_evidence.seats[fa.attacker.index()];
        match shown_suit.color() {
            CardColor::Red => decay_factor(&mut seat_ev.red, weights.neg_decay_color, floor),
            CardColor::Black => decay_factor(&mut seat_ev.black, weights.neg_decay_color, floor),
            CardColor::Colorless => {}
        }
    }

    fn infer_single_target_disrupt(
        &self,
        ctx: &mut BeliefCtx<'_>,
        actor: Seat,
        obs_target: Seat,
        target_loss: f32,
        actor_cost: f32,
    ) {
        let shadow = ctx.shadow;
        let weights = ctx.weights;
        let mut set = CounterfactualSet::new();
        let mut found_obs = false;
        for s in 0..SEAT_COUNT {
            let t = Seat(s);
            if t == actor || !shadow.seat(t).alive {
                continue;
            }
            let mut cf = Counterfactual::default();
            cf.delta_s[t.index()] = -target_loss;
            cf.delta_s[actor.index()] = -actor_cost;
            if let Some(idx) = set.push(cf)
                && t == obs_target
            {
                set.obs_idx = idx;
                found_obs = true;
            }
        }
        if found_obs {
            let _ = set.push_pass();
            update_from_counterfactuals(shadow, actor, &set, None, ctx.belief, weights);
        }
    }
}

impl BeliefUpdater for BayesianBeliefUpdater {
    fn on_event(
        &mut self,
        shadow: &PublicBoardShadow,
        event: &ViewEvent,
        belief: &mut BeliefState,
        weights: &EvalWeights,
    ) {
        match event {
            ViewEvent::GeneralsRevealed { generals, .. } => {
                self.apply_generals_prior(generals, belief, weights);
            }
            ViewEvent::PlayerDied { seat, role, .. } => {
                self.apply_hard_death_deduction(shadow, *seat, *role, belief);
            }
            ViewEvent::CardUsed {
                seat,
                kind,
                cards,
                targets,
            } => {
                if *kind != CardKind::Nullification {
                    self.flush_failed_fire_attack(shadow, belief, weights);
                }
                let mut ctx = BeliefCtx {
                    shadow,
                    belief,
                    weights,
                };
                self.on_card_used(&mut ctx, *seat, *kind, cards, targets);
            }
            ViewEvent::CardResponded { seat, kind, .. } => {
                let mut ctx = BeliefCtx {
                    shadow,
                    belief,
                    weights,
                };
                self.on_card_responded(&mut ctx, *seat, *kind);
            }
            ViewEvent::ResponsePassed {
                seat,
                reason,
                target_seat,
                trick_kind,
            } => {
                let mut ctx = BeliefCtx {
                    shadow,
                    belief,
                    weights,
                };
                // First run inverse planning using pre-pass HandNegEvidence, then decay HandNegEvidence!
                self.on_response_passed(&mut ctx, *seat, *reason, *target_seat, *trick_kind);
                self.update_hand_evidence_on_pass(
                    &mut ctx,
                    *seat,
                    *reason,
                    *target_seat,
                    *trick_kind,
                );
            }
            ViewEvent::JudgeRetried {
                judge_seat,
                retrier,
                new_suit,
                new_rank,
                ..
            } => {
                let mut ctx = BeliefCtx {
                    shadow,
                    belief,
                    weights,
                };
                self.on_judge_retried(&mut ctx, *judge_seat, *retrier, *new_suit, *new_rank);
            }
            ViewEvent::CardsMoved {
                card_count,
                from,
                to,
                ..
            } => {
                {
                    let mut ctx = BeliefCtx {
                        shadow,
                        belief,
                        weights,
                    };
                    self.on_cards_moved_for_skills(&mut ctx, *card_count, *from, *to);
                }
                self.update_hand_evidence_on_move(shadow, *card_count, *from, *to, belief);
            }
            ViewEvent::PhaseEnded {
                seat,
                phase: Phase::Play,
            } => {
                self.flush_failed_fire_attack(shadow, belief, weights);
                let p = shadow.seat(*seat);
                if p.alive && p.hand_count > 0 && !p.acted_offensively_in_play {
                    let floor = neg_floor(weights);
                    decay_factor(
                        &mut belief.hand_evidence.seats[seat.index()].offense,
                        weights.neg_decay_offense,
                        floor,
                    );
                }
            }
            ViewEvent::PindianResult {
                initiator,
                target,
                initiator_rank,
                target_rank,
                initiator_won,
                ..
            } => {
                let (loser, loser_rank) = if *initiator_won {
                    (*target, *target_rank)
                } else {
                    (*initiator, *initiator_rank)
                };
                if loser_rank.value() < 10 && shadow.seat(loser).hand_count > 0 {
                    let floor = neg_floor(weights);
                    decay_factor(
                        &mut belief.hand_evidence.seats[loser.index()].high_point,
                        weights.neg_decay_high_point,
                        floor,
                    );
                }
            }
            ViewEvent::HpRecovered { seat, amount } => {
                if let Some(PendingSkill::Jieyin { actor } | PendingSkill::Qingnang { actor }) =
                    shadow.pending_skill()
                    && actor != Seat::LORD
                    && *seat != actor
                {
                    let card_cost = avg_card_value(weights);
                    let mut set = CounterfactualSet::new();
                    let mut found_obs = false;
                    for s in 0..SEAT_COUNT {
                        let t = Seat(s);
                        if t == actor || !shadow.seat(t).alive {
                            continue;
                        }
                        if t != *seat && shadow.seat(t).hp >= shadow.seat(t).max_hp {
                            continue;
                        }
                        let mut cf = Counterfactual::default();
                        cf.delta_s[t.index()] =
                            hp_heal_delta(shadow.seat(t), *amount as i8, weights);
                        cf.delta_s[actor.index()] = -card_cost;
                        if t == Seat::LORD {
                            cf.lord_hp_delta = *amount as i8;
                        }
                        if let Some(idx) = set.push(cf)
                            && t == *seat
                        {
                            set.obs_idx = idx;
                            found_obs = true;
                        }
                    }
                    if found_obs {
                        let _ = set.push_pass();
                        update_from_counterfactuals(shadow, actor, &set, None, belief, weights);
                    }
                }
            }
            ViewEvent::PlayerTurnedOverChanged { seat, turned_over } => {
                if let Some(PendingSkill::Fangzhu { actor }) = shadow.pending_skill()
                    && actor != Seat::LORD
                    && *seat != actor
                {
                    let lost_hp = (shadow.seat(actor).max_hp - shadow.seat(actor).hp).max(1) as f32;
                    let draw_gain = lost_hp.min(4.0) * avg_card_value(weights);
                    let mut set = CounterfactualSet::new();
                    let mut found_obs = false;
                    for s in 0..SEAT_COUNT {
                        let t = Seat(s);
                        if t == actor || !shadow.seat(t).alive {
                            continue;
                        }
                        let flip_delta = if t == *seat {
                            if *turned_over {
                                -weights.turned_over_penalty
                            } else {
                                weights.turned_over_penalty
                            }
                        } else if shadow.seat(t).turned_over {
                            weights.turned_over_penalty
                        } else {
                            -weights.turned_over_penalty
                        };
                        let mut cf = Counterfactual::default();
                        cf.delta_s[t.index()] = flip_delta + draw_gain;
                        if let Some(idx) = set.push(cf)
                            && t == *seat
                        {
                            set.obs_idx = idx;
                            found_obs = true;
                        }
                    }
                    if found_obs {
                        let _ = set.push_pass();
                        update_from_counterfactuals(shadow, actor, &set, None, belief, weights);
                    }
                }
            }
            ViewEvent::SkillTriggered {
                seat,
                skill_id: SkillId::Songwei,
                ..
            } if *seat != Seat::LORD => {
                let mut set = CounterfactualSet::new();
                let mut obs = Counterfactual::default();
                obs.delta_s[Seat::LORD.index()] = 1.25 * avg_card_value(weights);
                set.obs_idx = set.push(obs).unwrap_or(0);
                let _ = set.push_pass();
                update_from_counterfactuals(shadow, *seat, &set, None, belief, weights);
            }
            _ => {}
        }
    }
}

#[inline]
fn neg_floor(weights: &EvalWeights) -> f32 {
    weights.neg_evidence_floor.max(MIN_NEG_EVIDENCE_WEIGHT)
}

#[inline]
fn decay_factor(val: &mut f32, mult: f32, floor: f32) {
    *val = (*val * mult).clamp(floor, 1.0);
}

fn expected_same_faction_prob(belief: &BeliefState, a: Seat, b: Seat) -> f64 {
    if a == b {
        return 1.0;
    }
    let mut same = 0.0f64;
    let mut total = 0.0f64;
    for (pi, &w) in belief.public_belief.iter().enumerate() {
        if w <= 0.0 || !w.is_finite() {
            continue;
        }
        total += w;
        let ra = perm_role(pi, a);
        let rb = perm_role(pi, b);
        let allied = matches!(
            (ra, rb),
            (Role::Lord | Role::Loyalist, Role::Lord | Role::Loyalist) | (Role::Rebel, Role::Rebel)
        );
        if allied {
            same += w;
        }
    }
    if total > 0.0 { same / total } else { 0.0 }
}

/// Holding probability marginalization `p_hold = 1 - (1 - p_single * w_neg)^hand_count`.
/// Strictly `0.0` whenever `hand_count == 0` (zero false blame!).
#[inline]
fn hold_probability(hand_count: usize, p_single: f64, w_neg: f64) -> f64 {
    if hand_count == 0 {
        return 0.0;
    }
    let p_card = (p_single * w_neg.max(0.0)).clamp(0.0, 1.0);
    1.0 - (1.0 - p_card).powi(hand_count.min(32) as i32)
}

#[inline]
fn avg_card_value(weights: &EvalWeights) -> f32 {
    0.85 * weights.hand_card_scale
}

fn hp_damage_delta(target: &PublicSeatShadow, amount: i8, weights: &EvalWeights) -> f32 {
    if !target.alive || amount <= 0 {
        return 0.0;
    }
    let cur = target.hp.max(0);
    let next = (cur - amount).max(0);
    let mut delta = effective_hp_value(next, target.max_hp, weights)
        - effective_hp_value(cur, target.max_hp, weights);
    // Lethal threat adds steep danger beyond normal HP curve drop.
    if cur > 0 && next == 0 {
        delta -= 2.40;
    }
    // Healthy masochism core partially mitigates 1-HP non-lethal damage.
    if cur >= 2
        && next >= 1
        && target
            .general
            .is_some_and(|g| general_archetype_profile(g).has(GeneralArchetype::Masochism))
    {
        delta += 0.45 * weights.masochism_healthy_bonus;
    }
    delta.min(-0.15)
}

fn hp_heal_delta(target: &PublicSeatShadow, amount: i8, weights: &EvalWeights) -> f32 {
    if !target.alive || amount <= 0 {
        return 0.0;
    }
    if target.hp <= 0 {
        // Rescuing a dying seat from death!
        return effective_hp_value(1, target.max_hp, weights) + 3.20;
    }
    let next = (target.hp + amount).min(target.max_hp);
    (effective_hp_value(next, target.max_hp, weights)
        - effective_hp_value(target.hp, target.max_hp, weights))
    .max(0.35)
}

fn damage_counterfactual(
    shadow: &PublicBoardShadow,
    actor: Seat,
    target: Seat,
    amount: i8,
    actor_cost: f32,
    weights: &EvalWeights,
) -> Counterfactual {
    let p = shadow.seat(target);
    let mut cf = Counterfactual::default();
    cf.delta_s[target.index()] = hp_damage_delta(p, amount, weights);
    cf.delta_s[actor.index()] = -actor_cost;
    if target == Seat::LORD {
        cf.lord_hp_delta = -amount;
    }
    if p.alive && p.hp > 0 && p.hp <= amount {
        cf.kill_seat = Some(target);
    }
    cf
}

fn trick_impact_on_target(target: &PublicSeatShadow, kind: CardKind, weights: &EvalWeights) -> f32 {
    let card_val = avg_card_value(weights);
    match kind {
        CardKind::Indulgence => {
            -(weights.judge_indulgence_penalty
                + weights.judge_indulgence_strength_scale * (target.hand_count.min(6) as f32))
        }
        CardKind::SupplyShortage => -weights.judge_shortage_penalty,
        CardKind::Lightning => -weights.judge_lightning_penalty * 2.0,
        CardKind::Duel
        | CardKind::FireAttack
        | CardKind::SavageAssault
        | CardKind::ArcheryAttack => hp_damage_delta(target, 1, weights),
        CardKind::Snatch | CardKind::Dismantlement | CardKind::Collateral => -1.25 * card_val,
        CardKind::ExNihilo => 2.0 * card_val,
        CardKind::PeachGarden => {
            if target.hp < target.max_hp {
                hp_heal_delta(target, 1, weights)
            } else {
                0.0
            }
        }
        CardKind::AmazingGrace => 0.9 * card_val,
        _ => 0.0,
    }
}

fn judge_effect_on_target(
    source: JudgeSource,
    suit: Suit,
    rank: Rank,
    target: &PublicSeatShadow,
    weights: &EvalWeights,
) -> f32 {
    match source {
        JudgeSource::Indulgence => {
            if suit == Suit::Heart {
                0.0
            } else {
                -(weights.judge_indulgence_penalty
                    + weights.judge_indulgence_strength_scale * (target.hand_count.min(6) as f32))
            }
        }
        JudgeSource::SupplyShortage => {
            if suit == Suit::Club {
                0.0
            } else {
                -weights.judge_shortage_penalty
            }
        }
        JudgeSource::Lightning => {
            if suit == Suit::Spade && (2..=9).contains(&rank.value()) {
                hp_damage_delta(target, 3, weights)
            } else {
                0.0
            }
        }
        JudgeSource::EightDiagram => {
            if suit.color() == CardColor::Red {
                0.0
            } else {
                hp_damage_delta(target, 1, weights)
            }
        }
        JudgeSource::Luoshen => {
            if suit.color() == CardColor::Black {
                1.35 * avg_card_value(weights)
            } else {
                0.0
            }
        }
        JudgeSource::Leiji { .. } => {
            if suit == Suit::Spade {
                hp_damage_delta(target, 2, weights)
            } else {
                0.0
            }
        }
        JudgeSource::Tieqi { .. } | JudgeSource::Unknown => 0.0,
    }
}

/// Fast zero-allocation baseline 8-`Seat` strength estimate over [`PublicBoardShadow`]
/// sharing [`EvalWeights`] and [`evaluator`] primitives.
fn shadow_base_strengths(
    shadow: &PublicBoardShadow,
    weights: &EvalWeights,
) -> [f32; SEAT_COUNT as usize] {
    let mut out = [0.0f32; SEAT_COUNT as usize];
    let card_val = avg_card_value(weights);

    for (s, slot) in out.iter_mut().enumerate() {
        let p = shadow.seat(Seat(s as u8));
        if !p.alive {
            continue;
        }
        let mut score = effective_hp_value(p.hp, p.max_hp, weights);
        let max_hand = p.hp.max(0) as usize;
        let in_limit = p.hand_count.min(max_hand) as f32;
        let overflow = p.hand_count.saturating_sub(max_hand) as f32;
        score += (in_limit + overflow * weights.hand_overflow_discount) * card_val;

        let is_burst = p
            .general
            .is_some_and(|g| general_archetype_profile(g).has(GeneralArchetype::BurstWeapon));
        for cid in p.equips.into_iter().flatten() {
            score += static_equip_value(card_def(cid).kind, is_burst, false, weights);
        }

        for j in &p.judge_zone {
            match j.virtual_as {
                CardKind::Indulgence => score -= weights.judge_indulgence_penalty,
                CardKind::SupplyShortage => score -= weights.judge_shortage_penalty,
                CardKind::Lightning => score -= weights.judge_lightning_penalty,
                _ => {}
            }
        }

        if p.turned_over {
            score -= weights.turned_over_penalty;
        }
        if p.chained {
            score -= 0.35 * weights.chained_elemental_penalty;
        }

        if let Some(gid) = p.general {
            let prof = general_archetype_profile(gid);
            if prof.has(GeneralArchetype::Masochism) {
                if p.hp >= 2 {
                    score += (p.hp - 1).min(3) as f32 * weights.masochism_healthy_bonus;
                } else if p.hp == 1 {
                    score -= weights.masochism_hp1_cliff_penalty;
                }
            }
            if prof.has(GeneralArchetype::DrawEngine) {
                score += weights.draw_engine_base_bonus;
            }
            if prof.has(GeneralArchetype::Disruption) {
                score += weights.disruption_base_bonus;
            }
            if prof.has(GeneralArchetype::TeamSustain) {
                score += weights.sustain_base_bonus;
            }
            if unused_limited_skill(gid, p.limited_used_mask) == Some(SkillId::Niepan) {
                score += weights.limited_niepan_residual;
            }
        }

        *slot = score.max(0.0);
    }

    out
}

/// Core 105-dimensional analytic Inverse Planning update (`< 0.05 ms`, zero heap allocations).
fn update_from_counterfactuals(
    shadow: &PublicBoardShadow,
    actor: Seat,
    set: &CounterfactualSet,
    p_hold: Option<f64>,
    belief: &mut BeliefState,
    weights: &EvalWeights,
) {
    if actor == Seat::LORD || set.len < 2 || set.obs_idx >= set.len {
        return;
    }
    if let Some(ph) = p_hold
        && ph <= 0.0
    {
        return;
    }

    let base_s = shadow_base_strengths(shadow, weights);
    let lord_p = shadow.seat(Seat::LORD);
    let lord_hp = lord_p.hp;
    let lord_max_hp = lord_p.max_hp;
    let lord_hand_len = lord_p.hand_count;
    let lord_alive = lord_p.alive;
    let card_val = avg_card_value(weights);

    let beta = f64::from(weights.inverse_planning_beta).max(0.05);
    let eps = f64::from(weights.anti_deception_epsilon).clamp(0.01, 0.50);
    let max_ll = f64::from(weights.max_log_likelihood_step).max(0.05);
    let uniform_floor = eps / (set.len as f64);

    let mut ll = [0.0f64; ROLE_PERM_COUNT];
    let mut ll_max = f64::NEG_INFINITY;
    let mut any_live = false;

    for pi in 0..ROLE_PERM_COUNT {
        let prior_w = belief.public_belief[pi];
        if prior_w <= 0.0 || !prior_w.is_finite() {
            continue;
        }
        any_live = true;

        // Precompute baseline faction totals for permutation `pi`.
        let mut s_lord_team = if lord_alive { base_s[0] } else { 0.0 };
        let mut s_rebel = 0.0f32;
        let mut alive_rebels = 0u8;
        let mut alive_loyalists = 0u8;
        let mut alive_count = u8::from(lord_alive);
        let mut renegade_alive = false;

        let perm = ROLE_PERMS[pi];
        for s in 1..usize::from(SEAT_COUNT) {
            if !shadow.seat(Seat(s as u8)).alive {
                continue;
            }
            alive_count += 1;
            match perm[s - 1] {
                Role::Loyalist => {
                    alive_loyalists += 1;
                    s_lord_team += base_s[s];
                }
                Role::Rebel => {
                    alive_rebels += 1;
                    s_rebel += base_s[s];
                }
                Role::Renegade => {
                    renegade_alive = true;
                }
                Role::Lord => {}
            }
        }

        let actor_role = perm_role(pi, actor);
        let phase_b = is_renegade_phase_b(
            alive_rebels,
            alive_loyalists,
            alive_count,
            lord_alive,
            renegade_alive,
        );
        let base_lord_danger = lord_danger_score(
            lord_hp,
            lord_hand_len,
            alive_rebels,
            alive_loyalists,
            weights,
        );
        let base_imbalance = (s_lord_team - s_rebel).abs();
        let base_lord_hp_val = effective_hp_value(lord_hp.max(0), lord_max_hp, weights);

        let mut q = [0.0f64; 16];
        let mut q_max = f64::NEG_INFINITY;

        for k in 0..set.len {
            let cf = &set.items[k];
            let mut d_lord_team = cf.delta_s[0];
            let mut d_rebel = 0.0f32;
            let mut d_renegade = 0.0f32;

            for s in 1..usize::from(SEAT_COUNT) {
                let ds = cf.delta_s[s];
                if ds == 0.0 {
                    continue;
                }
                match perm[s - 1] {
                    Role::Loyalist => d_lord_team += ds,
                    Role::Rebel => d_rebel += ds,
                    Role::Renegade => d_renegade += ds,
                    Role::Lord => {}
                }
            }

            // Account for 3-card Rebel kill reward under `pi`!
            if let Some(killed) = cf.kill_seat
                && killed != Seat::LORD
                && perm_role(pi, killed) == Role::Rebel
            {
                let reward = 3.0 * card_val;
                match actor_role {
                    Role::Lord | Role::Loyalist => d_lord_team += reward,
                    Role::Rebel => d_rebel += reward,
                    Role::Renegade => d_renegade += reward,
                }
            }

            // Extra Lord survival weight inside LordTeam.
            let new_lord_hp = (lord_hp + cf.lord_hp_delta).min(lord_max_hp);
            let d_lord_safety = if cf.lord_hp_delta != 0 {
                let new_val = effective_hp_value(new_lord_hp.max(0), lord_max_hp, weights);
                let mut extra = weights.lord_survival_weight * (new_val - base_lord_hp_val);
                if lord_hp > 0 && new_lord_hp <= 0 {
                    extra -= 4.5;
                } else if lord_hp <= 0 && new_lord_hp > 0 {
                    extra += 4.5;
                }
                extra
            } else {
                0.0
            };
            let eff_d_lord_team = d_lord_team + d_lord_safety;

            let val = match actor_role {
                Role::Lord | Role::Loyalist => {
                    if alive_rebels == 0 {
                        eff_d_lord_team - d_renegade
                    } else {
                        eff_d_lord_team - d_rebel
                    }
                }
                Role::Rebel => d_rebel - eff_d_lord_team,
                Role::Renegade => {
                    if phase_b {
                        d_renegade - (eff_d_lord_team + d_rebel)
                    } else {
                        let new_danger = lord_danger_score(
                            new_lord_hp,
                            lord_hand_len,
                            alive_rebels,
                            alive_loyalists,
                            weights,
                        );
                        let new_imbalance =
                            ((s_lord_team + d_lord_team) - (s_rebel + d_rebel)).abs();
                        -(new_danger - base_lord_danger)
                            - weights.renegade_balance_lambda * (new_imbalance - base_imbalance)
                            + weights.renegade_self_sustain_weight * d_renegade
                    }
                }
            };

            let qv = f64::from(val);
            q[k] = qv;
            if qv > q_max {
                q_max = qv;
            }
        }

        let mut denom = 0.0f64;
        for &qv in &q[..set.len] {
            denom += (beta * (qv - q_max)).exp();
        }
        let p_soft = if denom > 0.0 && denom.is_finite() {
            (beta * (q[set.obs_idx] - q_max)).exp() / denom
        } else {
            1.0 / (set.len as f64)
        };
        let p_act = (1.0 - eps) * p_soft + uniform_floor;
        let like = match p_hold {
            Some(ph) => (1.0 - ph) + ph * p_act,
            None => p_act,
        };
        let log_like = like.max(1e-12).ln();
        ll[pi] = log_like;
        if log_like > ll_max {
            ll_max = log_like;
        }
    }

    if !any_live || !ll_max.is_finite() {
        return;
    }

    for pi in 0..ROLE_PERM_COUNT {
        if belief.public_belief[pi] <= 0.0 || !belief.public_belief[pi].is_finite() {
            continue;
        }
        let step = (ll[pi] - ll_max).clamp(-max_ll, 0.0);
        belief.public_belief[pi] *= step.exp();
    }
    let _ = belief.normalize();
}
