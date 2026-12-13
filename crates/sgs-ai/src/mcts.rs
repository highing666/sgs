//! Zero-dependency Root-Parallel Belief-Biased SO-ISMCTS search engine with
//! availability-adjusted UCB1, canonicalized opponent interior keys, deep-tree
//! passive response folding, symmetric 1-`Round` / death truncation, and dual
//! online (`TimeLimit` + Early Stopping) / offline (`FixedSimulations`) budgets
//! (ADR-0006, spec 03 §5–§6).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sgs_core::{
    Action, CardId, CardKind, CardView, EquipSlot, GameRng, HandNegEvidence, MatchStatus, Prompt,
    PromptKind, RespondReason, RespondSkillHint, Role, SEAT_COUNT, Seat, SeatDeterminizer,
    SelectCardsReason, SimWorld, SkillId, StepOutcome, ViewerScope, ZoneCardPick, card_def,
};

use crate::belief::sample_uniform_roles;
use crate::candidates::{CandidateBreadth, canonicalize_cards, generate_candidates_with_breadth};
use crate::eval::{EvalContext, action_tie_key, masochist_safe_hp, mix_seed};
use crate::evaluator::{
    Evaluator, Faction, FactionValues, GeneralArchetype, MindsetAdvisor, general_archetype_profile,
};
use crate::observed::ObservedState;
use crate::prior::{PolicyPrior, ScoredCandidate};
use crate::respond::{NullifyDecisionInput, should_use_nullification_core};
use crate::{AiEngineMode, AiPreset, SearchBudget};

/// Fixed canonical logical worker slot count for `SearchBudget::FixedSimulations`.
///
/// `12` is evenly divisible by `1`, `2`, `3`, `4`, `6`, and `12`, so `Fast` (`1`), `Standard`
/// (`4`), `Master` (`6`), and custom `--threads` overrides up to `12` scale across full physical
/// cores while guaranteeing 100% bit-identical floating-point sums and chosen `Action`s for any
/// `(budget, seed)`.
pub(crate) const CANONICAL_FIXED_SLOTS: usize = 12;

/// Hard safety cap on real non-trivial simulation decision steps per rollout (spec 03 §5.1).
const MAX_SIM_DECISION_STEPS: u32 = 48;

/// Hard infinite-loop guard on total raw protocol prompts (including 0-option anti-leakage passes).
const MAX_SIM_RAW_STEPS: u32 = 512;

/// Availability-adjusted UCB1 exploration constant (scaled for `[0.0, 1.0]` `FactionValues`).
const UCB1_EXPLORATION_C: f64 = 0.72;

/// Progressive `PolicyPrior` bias weight decaying as `1 / (1 + visits)`.
const PRIOR_BIAS_WEIGHT: f64 = 0.10;

/// Softmax temperature translating integer `PolicyPrior` scores into normalized `[0, 1]` priors.
const PRIOR_SOFTMAX_TEMP: f64 = 80.0;

/// Maximum child edges retained per interior tree node to bound per-worker memory.
const MAX_INTERIOR_EDGES: usize = 24;

/// Batch size between shared Early-Stopping checks in `SearchBudget::TimeLimit`.
const EARLY_STOP_BATCH: u32 = 16;

/// Minimum total simulations across all workers before Early Stopping may fire.
const EARLY_STOP_MIN_SIMS: u32 = 128;

/// Minimum fraction of allocated wall-clock time elapsed before Early Stopping may fire.
const EARLY_STOP_MIN_TIME_FRAC: f64 = 0.25;

/// Minimum root visit share held by the leading action to trigger Early Stopping.
const EARLY_STOP_VISIT_SHARE: f64 = 0.75;

/// Minimum mean-value lead of the leading action over the runner-up for Early Stopping.
const EARLY_STOP_VALUE_LEAD: f64 = 0.08;

/// Salt mixed with `(step_seed, slot_idx)` to derive independent per-slot RNG streams.
const SLOT_SEED_SALT: u64 = 0x534C_4F54_9E37_79B9;

/// Immutable search context shared across all scoped worker threads with zero locking.
pub(crate) struct SearchContext<'a> {
    pub viewer: Seat,
    pub my_role: Role,
    pub preset: AiPreset,
    pub engine_mode: AiEngineMode,
    pub worker_threads: usize,
    pub prompt: &'a Prompt,
    pub view_revealed_roles: [Option<Role>; SEAT_COUNT as usize],
    pub observed: &'a ObservedState,
    pub determinizer: SeatDeterminizer,
    pub prior: &'a dyn PolicyPrior,
    pub evaluator: &'a dyn Evaluator,
    pub mindset: &'a dyn MindsetAdvisor,
    pub root_candidates: &'a [ScoredCandidate],
    pub budget: SearchBudget,
    pub seed: u64,
}

/// Root-level statistics produced by one logical worker slot.
struct SlotRootStats {
    visits: Vec<u32>,
    value_sum: Vec<f64>,
}

impl SlotRootStats {
    fn new(len: usize) -> Self {
        Self {
            visits: vec![0; len],
            value_sum: vec![0.0; len],
        }
    }
}

/// Canonicalized semantic action key stripping hidden `CardId`s for other `Seat`s' interior nodes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
struct CanonicalActionKey {
    tag: u8,
    card_kind: Option<CardKind>,
    skill_id: Option<SkillId>,
    targets: [u8; 4],
    target_len: u8,
    recast: bool,
    option: Option<u8>,
    card_count: u8,
}

/// Tree edge identity: exact legal `Action` at root & viewer's own interior nodes;
/// canonicalized semantic key for other `Seat`s' interior nodes (`depth > 0`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum EdgeKey {
    Exact(Action),
    Canonical(CanonicalActionKey),
}

struct TreeEdge {
    key: EdgeKey,
    child: Option<usize>,
    visits: u32,
    avail: u32,
    value_sum: f64,
    prior_prob: f32,
}

struct TreeNode {
    edges: Vec<TreeEdge>,
}

struct SearchTree {
    nodes: Vec<TreeNode>,
}

impl SearchTree {
    fn new_with_root(root_candidates: &[ScoredCandidate], root_priors: &[f32]) -> Self {
        let mut root_edges = Vec::with_capacity(root_candidates.len());
        for (idx, sc) in root_candidates.iter().enumerate() {
            root_edges.push(TreeEdge {
                key: EdgeKey::Exact(sc.action.clone()),
                child: None,
                visits: 0,
                avail: 0,
                value_sum: 0.0,
                prior_prob: root_priors[idx],
            });
        }
        let mut nodes = Vec::with_capacity(128);
        nodes.push(TreeNode { edges: root_edges });
        Self { nodes }
    }

    fn alloc_node(&mut self) -> usize {
        let idx = self.nodes.len();
        self.nodes.push(TreeNode {
            edges: Vec::with_capacity(4),
        });
        idx
    }

    fn extract_root_stats(&self) -> SlotRootStats {
        let root = &self.nodes[0];
        let mut stats = SlotRootStats::new(root.edges.len());
        for (i, e) in root.edges.iter().enumerate() {
            stats.visits[i] = e.visits;
            stats.value_sum[i] = e.value_sum;
        }
        stats
    }
}

/// Shared lock-free Early-Stopping coordinator used ONLY under `SearchBudget::TimeLimit`.
struct SharedTimeControl {
    deadline: Instant,
    early_stop_after: Instant,
    stop_flag: AtomicBool,
    total_sims: AtomicU32,
    root_visits: Vec<AtomicU32>,
    root_value_micros: Vec<AtomicU64>,
}

impl SharedTimeControl {
    fn new(allocated: Duration, root_len: usize) -> Self {
        let start = Instant::now();
        let deadline = start + allocated;
        let early_stop_after = start + allocated.mul_f64(EARLY_STOP_MIN_TIME_FRAC);
        Self {
            deadline,
            early_stop_after,
            stop_flag: AtomicBool::new(false),
            total_sims: AtomicU32::new(0),
            root_visits: (0..root_len).map(|_| AtomicU32::new(0)).collect(),
            root_value_micros: (0..root_len).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    #[inline]
    fn is_stopped(&self) -> bool {
        self.stop_flag.load(Ordering::Relaxed)
    }

    #[inline]
    fn check_deadline(&self) -> bool {
        if self.is_stopped() {
            return true;
        }
        if Instant::now() >= self.deadline {
            self.stop_flag.store(true, Ordering::Relaxed);
            return true;
        }
        false
    }

    fn record_batch_and_check_early_stop(
        &self,
        batch_sims: u32,
        delta_visits: &mut [u32],
        delta_values: &mut [f64],
    ) {
        if batch_sims == 0 {
            return;
        }
        let total = self.total_sims.fetch_add(batch_sims, Ordering::Relaxed) + batch_sims;
        for i in 0..delta_visits.len() {
            let dv = delta_visits[i];
            if dv > 0 {
                self.root_visits[i].fetch_add(dv, Ordering::Relaxed);
                let micros = (delta_values[i].max(0.0) * 1_000_000.0) as u64;
                self.root_value_micros[i].fetch_add(micros, Ordering::Relaxed);
                delta_visits[i] = 0;
                delta_values[i] = 0.0;
            }
        }

        let now = Instant::now();
        if now >= self.deadline {
            self.stop_flag.store(true, Ordering::Relaxed);
            return;
        }
        if now < self.early_stop_after || total < EARLY_STOP_MIN_SIMS || self.root_visits.len() < 2
        {
            return;
        }

        // Find top-1 and runner-up by shared root visits.
        let mut best_idx = 0usize;
        let mut best_v = 0u32;
        let mut second_idx = 1usize;
        let mut second_v = 0u32;
        for (i, av) in self.root_visits.iter().enumerate() {
            let v = av.load(Ordering::Relaxed);
            if v > best_v {
                second_idx = best_idx;
                second_v = best_v;
                best_idx = i;
                best_v = v;
            } else if v > second_v && i != best_idx {
                second_idx = i;
                second_v = v;
            }
        }

        if best_v == 0 || second_v == 0 {
            return;
        }
        let share = f64::from(best_v) / f64::from(total);
        if share < EARLY_STOP_VISIT_SHARE {
            return;
        }

        let best_mean = (self.root_value_micros[best_idx].load(Ordering::Relaxed) as f64)
            / (1_000_000.0 * f64::from(best_v));
        let second_mean = (self.root_value_micros[second_idx].load(Ordering::Relaxed) as f64)
            / (1_000_000.0 * f64::from(second_v));
        if best_mean - second_mean >= EARLY_STOP_VALUE_LEAD {
            self.stop_flag.store(true, Ordering::Relaxed);
        }
    }
}

/// Entry point for Root-Parallel Belief-Biased SO-ISMCTS.
pub(crate) fn search(ctx: &SearchContext<'_>) -> Action {
    let root_len = ctx.root_candidates.len();
    if root_len == 0 {
        return Action::Pass;
    }
    if root_len == 1 {
        return ctx.root_candidates[0].action.clone();
    }

    let root_priors = normalize_prior_scores(ctx.root_candidates);

    let slot_stats: Vec<SlotRootStats> = match ctx.budget {
        SearchBudget::FixedSimulations(total_sims) => {
            if total_sims == 0 {
                return ctx.root_candidates[0].action.clone();
            }
            run_fixed_simulations(ctx, &root_priors, total_sims)
        }
        SearchBudget::TimeLimit(room_cap) => {
            if room_cap.is_zero() {
                return ctx.root_candidates[0].action.clone();
            }
            run_time_limited(ctx, &root_priors, room_cap)
        }
    };

    // Deterministic fixed-order merge across all logical worker slots `0..W`.
    let mut merged_visits = vec![0u32; root_len];
    let mut merged_value_sum = vec![0.0f64; root_len];
    for stats in &slot_stats {
        for i in 0..root_len {
            merged_visits[i] = merged_visits[i].saturating_add(stats.visits[i]);
            merged_value_sum[i] += stats.value_sum[i];
        }
    }

    select_best_root_action(
        ctx.root_candidates,
        &merged_visits,
        &merged_value_sum,
        ctx.seed,
    )
}

/// Deterministic `FixedSimulations(N)` execution across `CANONICAL_FIXED_SLOTS` logical slots
/// mapped onto `ctx.worker_threads` physical OS threads via `std::thread::scope`.
/// NEVER checks wall-clock time or triggers Early Stopping.
fn run_fixed_simulations(
    ctx: &SearchContext<'_>,
    root_priors: &[f32],
    total_sims: u32,
) -> Vec<SlotRootStats> {
    let base = total_sims / (CANONICAL_FIXED_SLOTS as u32);
    let rem = total_sims % (CANONICAL_FIXED_SLOTS as u32);
    let slot_plans: [(usize, u32); CANONICAL_FIXED_SLOTS] = core::array::from_fn(|slot| {
        let sims = base + u32::from((slot as u32) < rem);
        (slot, sims)
    });

    let phys_threads = ctx.worker_threads.clamp(1, CANONICAL_FIXED_SLOTS);
    if phys_threads <= 1 {
        return slot_plans
            .iter()
            .map(|&(slot_idx, sims)| run_fixed_slot(ctx, root_priors, slot_idx, sims))
            .collect();
    }

    let mut ordered: Vec<Option<SlotRootStats>> =
        (0..CANONICAL_FIXED_SLOTS).map(|_| None).collect();

    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(phys_threads);
        for worker in 0..phys_threads {
            let start = worker * CANONICAL_FIXED_SLOTS / phys_threads;
            let end = (worker + 1) * CANONICAL_FIXED_SLOTS / phys_threads;
            let slice = &slot_plans[start..end];
            handles.push(scope.spawn(move || {
                let mut local = Vec::with_capacity(slice.len());
                for &(slot_idx, sims) in slice {
                    local.push((slot_idx, run_fixed_slot(ctx, root_priors, slot_idx, sims)));
                }
                local
            }));
        }
        for handle in handles {
            let pairs = handle.join().expect("SO-ISMCTS worker panicked");
            for (slot_idx, stats) in pairs {
                ordered[slot_idx] = Some(stats);
            }
        }
    });

    ordered
        .into_iter()
        .map(|opt| opt.expect("every canonical slot must complete"))
        .collect()
}

fn run_fixed_slot(
    ctx: &SearchContext<'_>,
    root_priors: &[f32],
    slot_idx: usize,
    sims: u32,
) -> SlotRootStats {
    if sims == 0 {
        return SlotRootStats::new(ctx.root_candidates.len());
    }
    let mut tree = SearchTree::new_with_root(ctx.root_candidates, root_priors);
    let slot_seed = mix_seed(ctx.seed, SLOT_SEED_SALT ^ (slot_idx as u64));
    let mut rng = GameRng::from_u64_seed(slot_seed);
    let mut path = Vec::with_capacity(16);
    let mut legal_buf = Vec::with_capacity(16);

    for _ in 0..sims {
        let _ = run_single_simulation(ctx, &mut tree, &mut rng, &mut path, &mut legal_buf);
    }
    tree.extract_root_stats()
}

/// Online `TimeLimit(room_cap)` execution with window complexity tiering and Early Stopping.
fn run_time_limited(
    ctx: &SearchContext<'_>,
    root_priors: &[f32],
    room_cap: Duration,
) -> Vec<SlotRootStats> {
    let preset_cap = Duration::from_millis(ctx.preset.default_time_cap_ms());
    let effective_cap = preset_cap.min(room_cap);
    let fraction = window_budget_fraction(ctx.prompt, ctx.root_candidates.len());
    let allocated = effective_cap
        .mul_f64(fraction)
        .max(Duration::from_millis(1))
        .min(effective_cap);

    let workers = ctx.worker_threads.max(1);
    let control = SharedTimeControl::new(allocated, ctx.root_candidates.len());

    if workers <= 1 {
        return vec![run_timed_worker(ctx, root_priors, 0, &control)];
    }

    let mut ordered: Vec<Option<SlotRootStats>> = (0..workers).map(|_| None).collect();
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for worker_idx in 0..workers {
            let ctrl = &control;
            handles.push(scope.spawn(move || {
                (
                    worker_idx,
                    run_timed_worker(ctx, root_priors, worker_idx, ctrl),
                )
            }));
        }
        for handle in handles {
            let (idx, stats) = handle.join().expect("SO-ISMCTS timed worker panicked");
            ordered[idx] = Some(stats);
        }
    });

    ordered
        .into_iter()
        .map(|opt| opt.expect("every timed worker must complete"))
        .collect()
}

fn run_timed_worker(
    ctx: &SearchContext<'_>,
    root_priors: &[f32],
    worker_idx: usize,
    control: &SharedTimeControl,
) -> SlotRootStats {
    let root_len = ctx.root_candidates.len();
    let mut tree = SearchTree::new_with_root(ctx.root_candidates, root_priors);
    let slot_seed = mix_seed(ctx.seed, SLOT_SEED_SALT ^ (worker_idx as u64));
    let mut rng = GameRng::from_u64_seed(slot_seed);
    let mut path = Vec::with_capacity(16);
    let mut legal_buf = Vec::with_capacity(16);

    let mut batch_sims = 0u32;
    let mut delta_visits = vec![0u32; root_len];
    let mut delta_values = vec![0.0f64; root_len];

    loop {
        if control.check_deadline() {
            break;
        }
        if let Some((root_edge_idx, root_val)) =
            run_single_simulation(ctx, &mut tree, &mut rng, &mut path, &mut legal_buf)
        {
            delta_visits[root_edge_idx] += 1;
            delta_values[root_edge_idx] += root_val;
            batch_sims += 1;
        } else {
            break;
        }

        if batch_sims >= EARLY_STOP_BATCH {
            control.record_batch_and_check_early_stop(
                batch_sims,
                &mut delta_visits,
                &mut delta_values,
            );
            batch_sims = 0;
            if control.is_stopped() {
                break;
            }
        }
    }

    if batch_sims > 0 {
        control.record_batch_and_check_early_stop(batch_sims, &mut delta_visits, &mut delta_values);
    }

    tree.extract_root_stats()
}

/// Window complexity budget tiering (spec 03 §6):
/// - `100%`: `PlayPhase`, dying `Peach`, `Nullification`, and 6 core combinatorial windows
/// - `45%`: routine `RespondCard`, `ChooseZoneCard`, routine `SelectCards`, multi-target `SelectTargets`
/// - `20%`: simple `ChooseOption`, `ChooseTriggerSkill`, small `SelectTargets`
fn window_budget_fraction(prompt: &Prompt, root_candidates_len: usize) -> f64 {
    match &prompt.kind {
        PromptKind::PlayPhase { .. }
        | PromptKind::GuanxingArrange { .. }
        | PromptKind::DistributeCards { .. } => 1.0,
        PromptKind::RespondCard {
            dying_ctx,
            nullify_ctx,
            ..
        } => {
            if dying_ctx.is_some() || nullify_ctx.is_some() {
                1.0
            } else {
                0.45
            }
        }
        PromptKind::SelectCards {
            reason,
            selectable_cards,
            min_count,
            ..
        } => {
            if *reason == SelectCardsReason::DiscardPhase
                && selectable_cards.len() > usize::from(*min_count)
                && root_candidates_len >= 4
            {
                1.0
            } else {
                0.45
            }
        }
        PromptKind::ChooseZoneCard { .. } => 0.45,
        PromptKind::SelectTargets { .. } => {
            if root_candidates_len > 2 {
                0.45
            } else {
                0.20
            }
        }
        PromptKind::ChooseOption { .. }
        | PromptKind::ChooseTriggerSkill { .. }
        | PromptKind::DraftLord { .. }
        | PromptKind::DraftOther { .. } => 0.20,
    }
}

/// Execute one complete SO-ISMCTS simulation (determinize -> select/expand -> rollout -> evaluate -> backprop).
/// Returns `(root_edge_idx, root_acting_faction_value)`.
fn run_single_simulation(
    ctx: &SearchContext<'_>,
    tree: &mut SearchTree,
    rng: &mut GameRng,
    path: &mut Vec<(usize, usize, Role)>,
    legal_buf: &mut Vec<Action>,
) -> Option<(usize, f64)> {
    path.clear();

    // 1. Sample a self-consistent `SimWorld` according to `AiEngineMode`.
    let (sampled_roles, evidence) = match ctx.engine_mode {
        AiEngineMode::FullSearch => (
            ctx.observed.sample_roles_with_revealed(
                ctx.viewer,
                ctx.my_role,
                ctx.view_revealed_roles,
                rng,
            ),
            *ctx.observed.hand_evidence(),
        ),
        AiEngineMode::NoBeliefSearch | AiEngineMode::HeuristicOnly => (
            sample_uniform_roles(ctx.viewer, ctx.my_role, ctx.view_revealed_roles, rng),
            HandNegEvidence::neutral(),
        ),
    };
    let mut world = ctx.determinizer.sample(sampled_roles, &evidence, rng);

    let root_alive_mask = alive_mask(&world);
    let root_alive_count = world.alive_count().max(1);
    let root_turn_count = world.turn_count();
    let root_dying_ignore_mask = match &ctx.prompt.kind {
        PromptKind::RespondCard {
            dying_ctx: Some(d), ..
        } => 1u8 << d.dying_seat.0,
        _ => 0u8,
    };

    // 2. Root selection (`depth == 0`, NEVER folded; exact legal `Action` keys).
    let root_edge_idx = select_root_edge(&mut tree.nodes[0]);
    let root_action = match &tree.nodes[0].edges[root_edge_idx].key {
        EdgeKey::Exact(a) => a.clone(),
        EdgeKey::Canonical(_) => ctx.root_candidates[root_edge_idx].action.clone(),
    };
    let root_role = world.player(ctx.viewer).role;
    path.push((0, root_edge_idx, root_role));

    let mut current_node_idx = if let Some(child) = tree.nodes[0].edges[root_edge_idx].child {
        Some(child)
    } else {
        let child = tree.alloc_node();
        tree.nodes[0].edges[root_edge_idx].child = Some(child);
        // Root expansion: first time visiting this root action, roll out immediately from child.
        None
    };

    // Apply root action; if somehow rejected by synthetic state, fall back to first legal action.
    if world.apply_action(root_action).is_err()
        && let Some(p) = world.current_prompt()
    {
        legal_buf.clear();
        world.legal_actions(&p, legal_buf);
        if let Some(fallback) = legal_buf.first().cloned() {
            let _ = world.apply_action(fallback);
        }
    }

    let mut outcome = world.step_until_decision();
    let mut decision_steps: u32 = 1;
    let mut raw_steps: u32 = 1;
    let mut expanded = current_node_idx.is_none();

    // 3. Tree traversal & rollout until truncation horizon.
    loop {
        if should_truncate(
            &outcome,
            &world,
            TruncationHorizon {
                root_alive_mask: root_alive_mask & !root_dying_ignore_mask,
                ignore_death_mask: root_dying_ignore_mask,
                root_alive_count,
                root_turn_count,
            },
            decision_steps,
            raw_steps,
        ) {
            break;
        }

        let prompt = match outcome {
            StepOutcome::NeedDecision(p) => p,
            StepOutcome::Finished(_) => break,
        };

        // Fast-path zero-option anti-leakage `Pass` prompts (e.g. Nullification / Dying checks
        // when the prompted seat holds no eligible cards/skills) without burning real decision steps.
        if is_forced_pass_prompt(&prompt) {
            if world.apply_action(Action::Pass).is_err() {
                break;
            }
            outcome = world.step_until_decision();
            raw_steps += 1;
            continue;
        }

        let acting_seat = prompt.seat;
        let acting_role = world.player(acting_seat).role;

        // Deep-tree response folding (`depth > 0`, NEVER folded at root).
        let chosen_action = if let Some(folded) = fold_deep_prompt(&world, &prompt) {
            folded
        } else if !expanded && let Some(node_idx) = current_node_idx {
            // Tree selection / expansion at interior node (`CandidateBreadth::Tree(3)`).
            let (edge_idx, concrete_action, did_expand) = select_or_expand_interior(
                ctx,
                tree,
                node_idx,
                &world,
                &prompt,
                acting_seat,
                legal_buf,
            );
            if let Some(e_idx) = edge_idx {
                path.push((node_idx, e_idx, acting_role));
                if did_expand {
                    let child = tree.alloc_node();
                    tree.nodes[node_idx].edges[e_idx].child = Some(child);
                    current_node_idx = None;
                    expanded = true;
                } else {
                    let next = if let Some(c) = tree.nodes[node_idx].edges[e_idx].child {
                        c
                    } else {
                        let c = tree.alloc_node();
                        tree.nodes[node_idx].edges[e_idx].child = Some(c);
                        c
                    };
                    current_node_idx = Some(next);
                }
            } else {
                expanded = true;
                current_node_idx = None;
            }
            concrete_action
        } else {
            // Fast rollout policy (`CandidateBreadth::Tree(1)`).
            choose_rollout_action(ctx, &world, &prompt, acting_seat, legal_buf)
        };

        if world.apply_action(chosen_action).is_err() {
            legal_buf.clear();
            world.legal_actions(&prompt, legal_buf);
            if let Some(fallback) = legal_buf.first().cloned() {
                let _ = world.apply_action(fallback);
            } else {
                break;
            }
        }

        outcome = world.step_until_decision();
        decision_steps += 1;
        raw_steps += 1;
    }

    // 4. Leaf evaluation via pluggable `Evaluator` + `MindsetAdvisor`.
    let raw_values = ctx.evaluator.evaluate(&world);
    let values = sanitize_values(ctx.mindset.adjust_values(&world, raw_values));

    // 5. Backpropagate `FactionValues` along the traversed path by each node's sampled `Faction`.
    for &(node_idx, edge_idx, acting_role) in path.iter() {
        let edge = &mut tree.nodes[node_idx].edges[edge_idx];
        edge.visits = edge.visits.saturating_add(1);
        edge.value_sum += f64::from(values.for_role(acting_role));
    }

    Some((root_edge_idx, f64::from(values.for_role(root_role))))
}

#[inline]
fn alive_mask(world: &SimWorld) -> u8 {
    let mut mask = 0u8;
    for s in 0..SEAT_COUNT {
        if world.player(Seat(s)).alive {
            mask |= 1u8 << s;
        }
    }
    mask
}

#[inline]
fn is_forced_pass_prompt(prompt: &Prompt) -> bool {
    matches!(
        &prompt.kind,
        PromptKind::RespondCard {
            selectable_cards,
            usable_skills,
            allow_pass: true,
            ..
        } if selectable_cards.is_empty() && usable_skills.is_empty()
    )
}

/// Check the 4 exact M4 truncation horizon conditions (spec 03 §5.1):
/// (a) `MatchStatus::Finished`
/// (b) Any `Player` died since root (after kill draw / discard penalties have settled)
/// (c) `alive_count` turns elapsed (symmetric 1 full `Round`)
/// (d) Hard safety cap of `48` decision steps
#[derive(Copy, Clone)]
struct TruncationHorizon {
    root_alive_mask: u8,
    ignore_death_mask: u8,
    root_alive_count: u8,
    root_turn_count: u16,
}

#[inline]
fn should_truncate(
    outcome: &StepOutcome,
    world: &SimWorld,
    horizon: TruncationHorizon,
    decision_steps: u32,
    raw_steps: u32,
) -> bool {
    if matches!(outcome, StepOutcome::Finished(_)) || world.status() == MatchStatus::Finished {
        return true;
    }
    if (alive_mask(world) & !horizon.ignore_death_mask) != horizon.root_alive_mask {
        return true;
    }
    if world.turn_count().saturating_sub(horizon.root_turn_count)
        >= u16::from(horizon.root_alive_count)
    {
        return true;
    }
    decision_steps >= MAX_SIM_DECISION_STEPS || raw_steps >= MAX_SIM_RAW_STEPS
}

#[inline]
fn sanitize_values(v: FactionValues) -> FactionValues {
    FactionValues {
        lord_team: if v.lord_team.is_finite() {
            v.lord_team.clamp(0.0, 1.0)
        } else {
            0.5
        },
        rebel: if v.rebel.is_finite() {
            v.rebel.clamp(0.0, 1.0)
        } else {
            0.5
        },
        renegade: if v.renegade.is_finite() {
            v.renegade.clamp(0.0, 1.0)
        } else {
            0.5
        },
    }
}

/// Availability-adjusted UCB1 selection at root (`depth == 0`).
fn select_root_edge(root: &mut TreeNode) -> usize {
    for edge in &mut root.edges {
        edge.avail = edge.avail.saturating_add(1);
    }

    // First expand unvisited edges in `PolicyPrior` order (highest prior first).
    let mut best_unvisited: Option<(usize, f32)> = None;
    for (idx, edge) in root.edges.iter().enumerate() {
        if edge.visits == 0 && best_unvisited.is_none_or(|(_, p)| edge.prior_prob > p) {
            best_unvisited = Some((idx, edge.prior_prob));
        }
    }
    if let Some((idx, _)) = best_unvisited {
        return idx;
    }

    // All root edges visited -> availability-adjusted UCB1 + decaying prior bias.
    let mut best_idx = 0usize;
    let mut best_score = f64::NEG_INFINITY;
    for (idx, edge) in root.edges.iter().enumerate() {
        let score = ucb1_avail_score(edge);
        if score > best_score {
            best_score = score;
            best_idx = idx;
        }
    }
    best_idx
}

/// Availability-adjusted UCB1 score with decaying `PolicyPrior` progressive bias.
#[inline]
fn ucb1_avail_score(edge: &TreeEdge) -> f64 {
    let visits = f64::from(edge.visits.max(1));
    let avail = f64::from(edge.avail.max(edge.visits).max(1));
    let q = edge.value_sum / visits;
    let explore = UCB1_EXPLORATION_C * (avail.ln().max(0.0) / visits).sqrt();
    let prior_bias = PRIOR_BIAS_WEIGHT * f64::from(edge.prior_prob) / (1.0 + visits);
    q + explore + prior_bias
}

/// Interior tree selection / expansion (`depth > 0`) using `CandidateBreadth::Tree(3)`,
/// exact `Action` keys for `acting_seat == viewer`, and canonicalized semantic keys for other seats.
fn select_or_expand_interior(
    ctx: &SearchContext<'_>,
    tree: &mut SearchTree,
    node_idx: usize,
    world: &SimWorld,
    prompt: &Prompt,
    acting_seat: Seat,
    legal_buf: &mut Vec<Action>,
) -> (Option<usize>, Action, bool) {
    let view = world.project_view(ViewerScope::Seat(acting_seat));
    let eval_ctx = EvalContext::from_sampled_world(&view, world, ctx.preset);
    let raw = generate_candidates_with_breadth(&eval_ctx, &view, CandidateBreadth::Tree(3));
    let mut scored = ctx.prior.score_candidates(&eval_ctx, &view, &raw);
    scored.retain(|sc| world.validate_action(prompt, &sc.action).is_ok());

    if scored.is_empty() {
        legal_buf.clear();
        world.legal_actions(prompt, legal_buf);
        let fallback = legal_buf.first().cloned().unwrap_or(Action::Pass);
        return (None, fallback, true);
    }

    scored.sort_by_key(|a| std::cmp::Reverse(a.score));
    let priors = normalize_prior_scores(&scored);

    let is_viewer = acting_seat == ctx.viewer;
    // Map concrete actions to `EdgeKey`, deduplicating canonical keys (keeping highest prior).
    // Deck-drawn prompts (`SubmitDistribution` / `SubmitGuanxing`) at `depth > 0` contain freshly
    // sampled `CardId`s that differ in every determinization, so canonicalizing them prevents
    // `MAX_INTERIOR_EDGES` saturation and preserves subtree depth even for `acting_seat == viewer`.
    let mut legal_entries: Vec<(EdgeKey, Action, f32)> = Vec::with_capacity(scored.len());
    for (idx, sc) in scored.into_iter().enumerate() {
        let key = if is_viewer
            && !matches!(
                sc.action,
                Action::SubmitDistribution { .. } | Action::SubmitGuanxing { .. }
            ) {
            EdgeKey::Exact(sc.action.clone())
        } else {
            EdgeKey::Canonical(canonicalize_action(&sc.action, &prompt.kind))
        };
        if !legal_entries.iter().any(|(k, _, _)| *k == key) {
            legal_entries.push((key, sc.action, priors[idx]));
        }
    }

    // Match legal entries against `tree.nodes[node_idx].edges`, creating missing edges and
    // incrementing `avail` ONLY for edges legal in this determinization.
    let node = &mut tree.nodes[node_idx];
    let mut matched: Vec<(usize, usize)> = Vec::with_capacity(legal_entries.len());

    for (entry_idx, (key, _, prior_prob)) in legal_entries.iter().enumerate() {
        if let Some(edge_idx) = node.edges.iter().position(|e| e.key == *key) {
            node.edges[edge_idx].avail = node.edges[edge_idx].avail.saturating_add(1);
            matched.push((edge_idx, entry_idx));
        } else if node.edges.len() < MAX_INTERIOR_EDGES {
            let edge_idx = node.edges.len();
            node.edges.push(TreeEdge {
                key: key.clone(),
                child: None,
                visits: 0,
                avail: 1,
                value_sum: 0.0,
                prior_prob: *prior_prob,
            });
            matched.push((edge_idx, entry_idx));
        }
    }

    if matched.is_empty() {
        return (None, legal_entries[0].1.clone(), true);
    }

    // Prefer expanding the highest-prior unvisited legal edge.
    let mut best_unvisited: Option<(usize, usize, f32)> = None;
    for &(edge_idx, entry_idx) in &matched {
        let edge = &node.edges[edge_idx];
        if edge.visits == 0 && best_unvisited.is_none_or(|(_, _, p)| edge.prior_prob > p) {
            best_unvisited = Some((edge_idx, entry_idx, edge.prior_prob));
        }
    }
    if let Some((edge_idx, entry_idx, _)) = best_unvisited {
        return (Some(edge_idx), legal_entries[entry_idx].1.clone(), true);
    }

    // All legal edges visited -> pick highest availability-adjusted UCB1 among legal edges.
    let mut best_pair = matched[0];
    let mut best_score = f64::NEG_INFINITY;
    for &(edge_idx, entry_idx) in &matched {
        let sc = ucb1_avail_score(&node.edges[edge_idx]);
        if sc > best_score {
            best_score = sc;
            best_pair = (edge_idx, entry_idx);
        }
    }
    (
        Some(best_pair.0),
        legal_entries[best_pair.1].1.clone(),
        false,
    )
}

/// Fast rollout policy after tree expansion (`CandidateBreadth::Tree(1)`).
fn choose_rollout_action(
    ctx: &SearchContext<'_>,
    world: &SimWorld,
    prompt: &Prompt,
    acting_seat: Seat,
    legal_buf: &mut Vec<Action>,
) -> Action {
    let view = world.project_view(ViewerScope::Seat(acting_seat));
    let eval_ctx = EvalContext::from_sampled_world(&view, world, ctx.preset);
    let raw = generate_candidates_with_breadth(&eval_ctx, &view, CandidateBreadth::Tree(1));
    let mut best: Option<(i32, Action)> = None;
    for act in raw {
        if world.validate_action(prompt, &act).is_ok() {
            let sc = ctx.prior.score_action(&eval_ctx, &view, &act);
            if best.as_ref().is_none_or(|(b_sc, _)| sc > *b_sc) {
                best = Some((sc, act));
            }
        }
    }
    if let Some((_, act)) = best {
        return act;
    }
    legal_buf.clear();
    world.legal_actions(prompt, legal_buf);
    legal_buf.first().cloned().unwrap_or(Action::Pass)
}

/// Deep-tree (`depth > 0`) passive response & passive trigger-skill folding using fast
/// sampled-`Role`-aware and masochism-aware heuristics (zero `PlayerView` projection!).
///
/// NEVER invoked at root (`depth == 0`).
fn fold_deep_prompt(world: &SimWorld, prompt: &Prompt) -> Option<Action> {
    let seat = prompt.seat;
    match &prompt.kind {
        PromptKind::RespondCard {
            reason,
            required_cards,
            selectable_cards,
            usable_skills,
            min_count,
            max_count,
            allow_pass,
            nullify_ctx,
            dying_ctx,
            source_seat,
            target_seat,
            ..
        } => {
            let cheapest = find_cheapest_response(
                world,
                seat,
                selectable_cards,
                usable_skills,
                *min_count,
                *max_count,
                dying_ctx.is_some(),
            );
            let Some(resp_action) = cheapest else {
                return allow_pass.then_some(Action::Pass);
            };
            if !*allow_pass {
                return Some(resp_action);
            }

            let me = world.player(seat);
            let my_role = me.role;
            let my_faction = Faction::from_role(my_role);

            // 1. Dying window (`Peach` / `Alcohol`): sampled-Role + Renegade Phase A/B aware.
            if let Some(dying) = dying_ctx {
                if dying.dying_seat == seat {
                    return Some(resp_action);
                }
                let victim_role = world.player(dying.dying_seat).role;
                if Faction::from_role(victim_role) == my_faction {
                    return Some(resp_action);
                }
                // Renegade anti-Kingmaking: save endangered Lord whenever >2 players live
                // (Lord dying while any Rebel or Loyalist lives hands victory to Rebels).
                if my_role == Role::Renegade && victim_role == Role::Lord && world.alive_count() > 2
                {
                    return Some(resp_action);
                }
                return Some(Action::Pass);
            }

            // 2. Nullification window: sampled-Role + shared Nullification decision matrix.
            if let Some(nullify) = nullify_ctx {
                let target = nullify.target_seat.or(*source_seat);
                let protect_target = target.is_some_and(|t| {
                    let tr = world.player(t).role;
                    t == seat
                        || Faction::from_role(tr) == my_faction
                        || (my_role == Role::Renegade
                            && tr == Role::Lord
                            && world.alive_count() > 2
                            && (world.player(Seat::LORD).hp <= 1
                                || (alive_rebel_count(world) > 0
                                    && world.player(Seat::LORD).hp <= 2)))
                });
                let hostile_target = target.is_some_and(|t| {
                    let tr = world.player(t).role;
                    t != seat
                        && Faction::from_role(tr) != my_faction
                        && !(my_role == Role::Renegade
                            && tr == Role::Lord
                            && world.alive_count() > 2
                            && (alive_rebel_count(world) > 0 || world.player(Seat::LORD).hp <= 2))
                });

                let should_nullify = should_use_nullification_core(NullifyDecisionInput {
                    trick_kind: nullify.trick_kind,
                    currently_effective: nullify.currently_effective,
                    protect_target,
                    hostile_target,
                    strong_hostile_counter: hostile_target,
                    target_vulnerable_to_strip: target.is_some_and(|t| {
                        world.hand(t).len() <= 2 || world.equip(t, EquipSlot::Armor).is_some()
                    }),
                    target_low_hp_for_aoe: target.is_some_and(|t| {
                        let hp = world.player(t).hp;
                        hp <= 1 || (t == Seat::LORD && hp <= 2)
                    }),
                });

                return Some(if should_nullify {
                    resp_action
                } else {
                    Action::Pass
                });
            }

            // 3. Lord Skill chain (`Hujia` / `Jijiang`).
            if matches!(reason, RespondReason::Hujia | RespondReason::Jijiang) {
                let help_lord = my_role == Role::Loyalist
                    || (my_role == Role::Renegade
                        && alive_rebel_count(world) > 0
                        && world.player(Seat::LORD).hp <= 2);
                return Some(if help_lord { resp_action } else { Action::Pass });
            }

            // 4. Collateral: avoid slashing a low-HP ally.
            if *reason == RespondReason::Collateral
                && let Some(victim) = *target_seat
                && victim != seat
                && Faction::from_role(world.player(victim).role) == my_faction
                && world.player(victim).hp <= 2
            {
                return Some(Action::Pass);
            }

            // 5. Luanwu (`LoseHp`, not `Damage` -> masochism does NOT trigger!): respond if possible.
            if *reason == RespondReason::Luanwu {
                return Some(resp_action);
            }

            // 6. Standard `Jink` / `Slash` defense with masochism awareness.
            let source_drunk = source_seat.is_some_and(|s| world.player(s).drunk);
            if me.hp <= 1 || source_drunk {
                return Some(resp_action);
            }

            let asking_jink = required_cards.contains(&CardKind::Jink);
            let is_masochist = !me.skills_sealed
                && general_archetype_profile(me.general).has(GeneralArchetype::Masochism);
            if asking_jink && is_masochist && me.hp >= masochist_safe_hp(my_role) && !me.chained {
                // Healthy masochism general taking 1 non-lethal hit prefers converting damage to cards
                // unless holding surplus Jinks.
                let jinks = world
                    .hand(seat)
                    .iter()
                    .filter(|&&cid| card_def(cid).kind == CardKind::Jink)
                    .count();
                if jinks <= 1 {
                    return Some(Action::Pass);
                }
            }

            Some(resp_action)
        }
        PromptKind::ChooseTriggerSkill { options, .. } => {
            if options.is_empty() {
                return Some(Action::Pass);
            }
            // `Jieming` requires picking a seat with `hand < max_hp.min(5)` (`allow_pass = false`).
            // Only auto-trigger inside `depth > 0` rollouts when a same-faction seat actually
            // benefits; otherwise fold to `Pass` so simulated `xunyu` never feeds cards to enemies.
            if options.len() == 1 && options[0].skill_id == SkillId::Jieming {
                let my_role = world.player(seat).role;
                let my_faction = Faction::from_role(my_role);
                let renegade_help_lord = my_role == Role::Renegade
                    && world.alive_count() > 2
                    && alive_rebel_count(world) > 0
                    && world.player(Seat::LORD).hp <= 2;
                let has_ally_needing_cards = (0..SEAT_COUNT).any(|s| {
                    let ps = world.player(Seat(s));
                    let friendly = Faction::from_role(ps.role) == my_faction
                        || (renegade_help_lord && ps.role == Role::Lord);
                    ps.alive
                        && friendly
                        && world.hand(Seat(s)).len() < usize::from(ps.max_hp.clamp(0, 5) as u8)
                });
                return Some(if has_ally_needing_cards {
                    Action::TriggerSkill {
                        skill_id: SkillId::Jieming,
                    }
                } else {
                    Action::Pass
                });
            }
            // Explicit allowlist of strictly passive, always-beneficial triggers safe to fold at `depth > 0`.
            // Tactical active triggers (`Guanxing`, `Qiaobian`, `Liuli`, `Fenwei`, `Blade`, `Axe`,
            // `IceSword`, `Fan`, `Guicai`, `Guidao`, `Fangzhu`, `Hujia`, `Jijiang`, `Songwei`,
            // `Qianxun`, `Tuxi`, `Haoshi`, `Leiji`, `Liyu`, etc.) return `None` so SO-ISMCTS
            // branches over them normally with `Tree(1..=3)` breadth!
            if options
                .iter()
                .all(|o| is_strictly_passive_trigger_skill(o.skill_id))
            {
                return Some(Action::TriggerSkill {
                    skill_id: options[0].skill_id,
                });
            }
            None
        }
        _ => None,
    }
}

/// Strictly passive, unconditionally beneficial trigger skills safe to auto-trigger inside `depth > 0`
/// deep rollouts without suppressing tactical active trigger choices.
#[inline]
fn is_strictly_passive_trigger_skill(skill: SkillId) -> bool {
    matches!(
        skill,
        SkillId::Jianxiong
            | SkillId::Fankui
            | SkillId::Tiandu
            | SkillId::Yiji
            | SkillId::Luoshen
            | SkillId::Xingshang
            | SkillId::Tieqi
            | SkillId::Jizhi
            | SkillId::Yajiao
            | SkillId::Yingzi
            | SkillId::Lianying
            | SkillId::Xiaoji
            | SkillId::Biyue
            | SkillId::Niepan
            | SkillId::Bazhen
            | SkillId::EightDiagram
            | SkillId::SilverLion
            | SkillId::KylinBow
            | SkillId::DoubleSwords
    )
}

fn find_cheapest_response(
    world: &SimWorld,
    seat: Seat,
    selectable_cards: &[CardId],
    usable_skills: &[RespondSkillHint],
    min_count: u8,
    max_count: u8,
    is_dying: bool,
) -> Option<Action> {
    let mut best: Option<(i32, Action)> = None;

    if min_count == 1 && max_count == 1 {
        for &cid in selectable_cards {
            let def = card_def(cid);
            let cost = match def.kind {
                CardKind::Alcohol if is_dying => 10,
                CardKind::Slash => 25,
                CardKind::Jink => 30,
                CardKind::Peach => 45,
                CardKind::Nullification => 40,
                CardKind::FireSlash | CardKind::ThunderSlash => 38,
                _ => 50,
            };
            if best.as_ref().is_none_or(|(b, _)| cost < *b) {
                best = Some((
                    cost,
                    Action::SubmitResponse {
                        cards: vec![cid],
                        as_card: None,
                        skill_id: None,
                    },
                ));
            }
        }
    }

    let hand = world.hand(seat);
    for hint in usable_skills {
        match hint.card_count {
            1 => {
                for &cid in &hint.eligible_cards {
                    let in_hand = hand.contains(&cid);
                    let cost = fast_card_keep_cost(cid) + if in_hand { 6 } else { 30 };
                    if best.as_ref().is_none_or(|(b, _)| cost < *b) {
                        best = Some((
                            cost,
                            Action::SubmitResponse {
                                cards: vec![cid],
                                as_card: Some(hint.output_kind),
                                skill_id: Some(hint.skill_id),
                            },
                        ));
                    }
                }
            }
            2 if hint.eligible_cards.len() >= 2 => {
                let mut cheapest_two = [(i32::MAX, CardId(0)); 2];
                for &cid in &hint.eligible_cards {
                    let c = fast_card_keep_cost(cid);
                    if c < cheapest_two[0].0 {
                        cheapest_two[1] = cheapest_two[0];
                        cheapest_two[0] = (c, cid);
                    } else if c < cheapest_two[1].0 {
                        cheapest_two[1] = (c, cid);
                    }
                }
                let cost = cheapest_two[0].0 + cheapest_two[1].0 + 18;
                if best.as_ref().is_none_or(|(b, _)| cost < *b) {
                    best = Some((
                        cost,
                        Action::SubmitResponse {
                            cards: canonicalize_cards(vec![cheapest_two[0].1, cheapest_two[1].1]),
                            as_card: Some(hint.output_kind),
                            skill_id: Some(hint.skill_id),
                        },
                    ));
                }
            }
            _ => {}
        }
    }

    best.map(|(_, a)| a)
}

#[inline]
fn fast_card_keep_cost(cid: CardId) -> i32 {
    let cv = CardView::from_card_id(cid);
    match cv.kind {
        CardKind::Peach => 95,
        CardKind::Nullification => 85,
        CardKind::ExNihilo => 80,
        CardKind::Alcohol => 68,
        CardKind::Jink => 62,
        CardKind::Indulgence | CardKind::SupplyShortage => 65,
        CardKind::Slash => 42,
        CardKind::FireSlash | CardKind::ThunderSlash => 50,
        _ => 45,
    }
}

#[inline]
fn alive_rebel_count(world: &SimWorld) -> u8 {
    let mut n = 0u8;
    for s in 0..SEAT_COUNT {
        let p = world.player(Seat(s));
        if p.alive && p.role == Role::Rebel {
            n += 1;
        }
    }
    n
}

/// Rank-tier buckets for canonicalizing another seat's `SelectCardsReason::Pindian` response
/// inside `depth > 0` search trees without exploding across 40+ `CardKind` variants.
const PINDIAN_RANK_TIER_LOW: u8 = 0;
const PINDIAN_RANK_TIER_MID: u8 = 1;
const PINDIAN_RANK_TIER_HIGH: u8 = 2;

#[inline]
const fn pindian_rank_tier(rank: u8) -> u8 {
    if rank <= 5 {
        PINDIAN_RANK_TIER_LOW
    } else if rank <= 9 {
        PINDIAN_RANK_TIER_MID
    } else {
        PINDIAN_RANK_TIER_HIGH
    }
}

/// Strip hidden `CardId`s from another `Seat`'s interior `Action` into a canonical semantic key
/// `(ActionTag, CardKind/SkillId, targets, recast, option, card_count)`.
fn canonicalize_action(action: &Action, prompt_kind: &PromptKind) -> CanonicalActionKey {
    let mut key = CanonicalActionKey {
        tag: 0,
        card_kind: None,
        skill_id: None,
        targets: [u8::MAX; 4],
        target_len: 0,
        recast: false,
        option: None,
        card_count: 0,
    };

    let fill_targets = |k: &mut CanonicalActionKey, targets: &[Seat]| {
        k.target_len = targets.len().min(4) as u8;
        for (i, &t) in targets.iter().take(4).enumerate() {
            k.targets[i] = t.0;
        }
    };

    match action {
        Action::Pass => {
            key.tag = 0;
        }
        Action::PickGeneral { general_id } => {
            key.tag = 1;
            key.option = Some(general_id.0);
        }
        Action::UseCard {
            cards,
            targets,
            as_card,
            recast,
            skill_id,
        } => {
            key.tag = 2;
            key.card_kind = (*as_card).or_else(|| cards.first().map(|&c| card_def(c).kind));
            key.skill_id = *skill_id;
            fill_targets(&mut key, targets);
            key.recast = *recast;
            key.card_count = cards.len().min(255) as u8;
        }
        Action::UseActiveSkill {
            skill_id,
            cards,
            targets,
            option,
        } => {
            key.tag = 3;
            key.skill_id = Some(*skill_id);
            fill_targets(&mut key, targets);
            key.option = *option;
            key.card_count = cards.len().min(255) as u8;
        }
        Action::EndPlayPhase => {
            key.tag = 4;
        }
        Action::SubmitResponse {
            cards,
            as_card,
            skill_id,
        } => {
            key.tag = 5;
            key.card_kind = (*as_card).or_else(|| cards.first().map(|&c| card_def(c).kind));
            key.skill_id = *skill_id;
            key.card_count = cards.len().min(255) as u8;
        }
        Action::PickZoneCard { pick } => {
            key.tag = 6;
            key.option = Some(match pick {
                ZoneCardPick::Hand { .. } => 0,
                ZoneCardPick::Equip { slot } => 10 + (*slot as u8),
                ZoneCardPick::Judge { index } => 20 + (*index).min(200),
            });
        }
        Action::SubmitGuanxing { top, bottom } => {
            key.tag = 7;
            key.card_count = top.len().min(255) as u8;
            key.option = Some(bottom.len().min(255) as u8);
        }
        Action::SubmitDistribution { assignments } => {
            key.tag = 8;
            key.card_count = assignments.len().min(255) as u8;
            let mut len = 0usize;
            for a in assignments {
                if len < 4 && !key.targets[..len].contains(&a.target.0) {
                    key.targets[len] = a.target.0;
                    len += 1;
                }
            }
            key.target_len = len as u8;
        }
        Action::ConfirmCards { cards } => {
            key.tag = 9;
            key.card_count = cards.len().min(255) as u8;
            if cards.len() == 1 {
                if matches!(
                    prompt_kind,
                    PromptKind::SelectCards {
                        reason: SelectCardsReason::Pindian,
                        ..
                    }
                ) {
                    // For opponent Pindian responses, rank tier (low/mid/high) drives outcome;
                    // keying by CardKind would explode into 40+ edges and saturate MAX_INTERIOR_EDGES.
                    key.option = Some(pindian_rank_tier(card_def(cards[0]).rank.value()));
                } else {
                    key.card_kind = Some(card_def(cards[0]).kind);
                }
            }
        }
        Action::ConfirmTargets { targets } => {
            key.tag = 10;
            fill_targets(&mut key, targets);
        }
        Action::TriggerSkill { skill_id } => {
            key.tag = 11;
            key.skill_id = Some(*skill_id);
        }
        Action::SelectOption { option_index } => {
            key.tag = 12;
            key.option = Some(*option_index);
        }
    }

    key
}

/// Convert integer `PolicyPrior` scores into normalized softmax probabilities in `(0, 1]`.
fn normalize_prior_scores(candidates: &[ScoredCandidate]) -> Vec<f32> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let max_score = candidates.iter().map(|c| c.score).max().unwrap_or(0) as f64;
    let mut weights = Vec::with_capacity(candidates.len());
    let mut sum = 0.0f64;
    for sc in candidates {
        let z = ((f64::from(sc.score) - max_score) / PRIOR_SOFTMAX_TEMP).clamp(-12.0, 0.0);
        let w = z.exp();
        weights.push(w);
        sum += w;
    }
    let inv = if sum > 0.0 { 1.0 / sum } else { 1.0 };
    weights.into_iter().map(|w| (w * inv) as f32).collect()
}

/// Select the final root `Action` by highest visit count, breaking ties by mean value,
/// `PolicyPrior` score, and deterministic `action_tie_key(seed, &action)`.
fn select_best_root_action(
    candidates: &[ScoredCandidate],
    visits: &[u32],
    value_sum: &[f64],
    seed: u64,
) -> Action {
    let stats_at = |idx: usize| RootEdgeStats {
        visits: visits[idx],
        mean_q: mean_value(value_sum[idx], visits[idx]),
        prior: candidates[idx].score,
        tie_key: action_tie_key(seed, &candidates[idx].action),
    };
    let mut best_idx = 0usize;
    let mut best_stats = stats_at(0);
    for i in 1..candidates.len() {
        let cur = stats_at(i);
        if compare_root_stats(cur, best_stats) == std::cmp::Ordering::Greater {
            best_idx = i;
            best_stats = cur;
        }
    }
    candidates[best_idx].action.clone()
}

#[derive(Copy, Clone, Debug)]
struct RootEdgeStats {
    visits: u32,
    mean_q: f64,
    prior: i32,
    tie_key: u64,
}

#[inline]
fn mean_value(sum: f64, visits: u32) -> f64 {
    if visits == 0 {
        0.0
    } else {
        sum / f64::from(visits)
    }
}

fn compare_root_stats(a: RootEdgeStats, b: RootEdgeStats) -> std::cmp::Ordering {
    a.visits
        .cmp(&b.visits)
        .then_with(|| a.mean_q.total_cmp(&b.mean_q))
        .then_with(|| a.prior.cmp(&b.prior))
        .then_with(|| a.tie_key.cmp(&b.tie_key))
}
