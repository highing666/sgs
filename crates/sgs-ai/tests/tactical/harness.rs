use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;

use sgs_ai::{AiPreset, AiSeat, SearchBudget};
use sgs_core::{
    Action, CardId, CardKind, GameEvent, GameState, PlayerView, Prompt, PromptKind, RecordingSink,
    Role, SEAT_COUNT, ScenarioBuilder, ScenarioRunner, Seat, SeatDeterminizer, SkillId,
    StepOutcome, ViewEvent, ViewerScope, apply_action, card_def, project_events, project_view,
    step_until_decision, validate_action, verify_zero_leakage_with_events,
};

/// Apply an explicit 8-seat role assignment preserving valid Junzheng quotas.
pub fn apply_roles(mut builder: ScenarioBuilder, roles: [Role; 8]) -> ScenarioBuilder {
    for (idx, role) in roles.into_iter().enumerate() {
        builder = builder.seat_role(Seat(idx as u8), role);
    }
    builder
}

use super::predicates::{ActionPredicate, describe_action};

/// Tactical category grouping for the M5 expert puzzle suite.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TacticalCategory {
    LoyalistProtection,
    RebelFocusFire,
    RenegadeControl,
    NullificationControl,
    MasochismChainRetrial,
    SignatureCombos,
}

impl TacticalCategory {
    pub const ALL: [Self; 6] = [
        Self::LoyalistProtection,
        Self::RebelFocusFire,
        Self::RenegadeControl,
        Self::NullificationControl,
        Self::MasochismChainRetrial,
        Self::SignatureCombos,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::LoyalistProtection => "1. 忠臣保主与协同 (Loyalist Protection & Synergy)",
            Self::RebelFocusFire => "2. 反贼集火/补刀与防误收 (Rebel Focus-Fire & Anti-FF)",
            Self::RenegadeControl => "3. 内奸控场与防 Kingmaking (Renegade Control & Anti-KM)",
            Self::NullificationControl => "4. 核心【无懈可击】留存与克制 (Nullification Control)",
            Self::MasochismChainRetrial => {
                "5. 卖血将控刀/属性 Chained/改判 Retrial 协同 (Masochism/Chain/Retrial)"
            }
            Self::SignatureCombos => "6. 32 General 招牌连招与必杀 (32-General Signature Combos)",
        }
    }
}

/// Zero-cheating scenario driver capturing emit-time per-seat `ViewEvent`s across real prelude `Action`s.
pub struct TacticalSession {
    state: GameState,
    seat_logs: [Vec<ViewEvent>; SEAT_COUNT as usize],
    prelude_actions: usize,
}

impl TacticalSession {
    pub fn new(runner: ScenarioRunner) -> Self {
        Self {
            state: *runner.state(),
            seat_logs: std::array::from_fn(|_| Vec::new()),
            prelude_actions: 0,
        }
    }

    fn record_and_audit_events(&mut self, events: &[GameEvent]) {
        self.state
            .verify_invariants()
            .expect("TacticalSession invariant violated during prelude");
        verify_zero_leakage_with_events(&self.state, events)
            .expect("TacticalSession zero-leakage violated during prelude");
        for s in 0..SEAT_COUNT {
            let projected = project_events(&self.state, ViewerScope::Seat(Seat(s)), events);
            self.seat_logs[usize::from(s)].extend(projected);
        }
    }

    pub fn find_hand_card(&self, seat: Seat, kind: CardKind) -> CardId {
        self.state
            .zones
            .hand(seat)
            .iter()
            .copied()
            .find(|&cid| card_def(cid).kind == kind)
            .unwrap_or_else(|| {
                panic!("TacticalSession: Seat({}) hand has no {kind:?}", seat.0);
            })
    }

    pub fn step_to_prompt(&mut self) -> Prompt {
        let mut sink = RecordingSink::new();
        let outcome = step_until_decision(&mut self.state, &mut sink);
        self.record_and_audit_events(sink.events());
        match outcome {
            StepOutcome::NeedDecision(p) => p,
            StepOutcome::Finished(res) => {
                panic!("TacticalSession: match finished ({res:?}) before target prompt")
            }
        }
    }

    pub fn act(&mut self, expected_seat: Seat, action: Action) {
        let prompt = self.step_to_prompt();
        assert_eq!(
            prompt.seat, expected_seat,
            "TacticalSession prelude expected prompt for Seat({}), got Seat({}) ({:?})",
            expected_seat.0, prompt.seat.0, prompt.kind
        );
        validate_action(&self.state, &prompt, &action).unwrap_or_else(|err| {
            panic!(
                "TacticalSession prelude illegal action {action:?} for Seat({}): {err:?}",
                expected_seat.0
            )
        });
        let mut sink = RecordingSink::new();
        apply_action(&mut self.state, action, &mut sink).expect("apply prelude action");
        self.prelude_actions += 1;
        self.record_and_audit_events(sink.events());
    }

    pub fn use_card(&mut self, seat: Seat, kind: CardKind, targets: Vec<Seat>) {
        let cid = self.find_hand_card(seat, kind);
        self.act(
            seat,
            Action::UseCard {
                cards: vec![cid],
                targets,
                as_card: None,
                recast: false,
                skill_id: None,
            },
        );
    }

    #[allow(dead_code)]
    pub fn end_play(&mut self, seat: Seat) {
        self.act(seat, Action::EndPlayPhase);
    }

    #[allow(dead_code)]
    pub fn pass(&mut self, seat: Seat) {
        self.act(seat, Action::Pass);
    }

    #[allow(dead_code)]
    pub fn trigger_skill(&mut self, seat: Seat, skill_id: SkillId) {
        self.act(seat, Action::TriggerSkill { skill_id });
    }

    /// Pass prompts (or end PlayPhase / discard excess if needed) until `pred(&prompt)` holds.
    pub fn pass_until(&mut self, mut pred: impl FnMut(&Prompt) -> bool) -> Prompt {
        for _ in 0..256 {
            let prompt = self.step_to_prompt();
            if pred(&prompt) {
                return prompt;
            }
            let action = match &prompt.kind {
                PromptKind::PlayPhase { .. } => Action::EndPlayPhase,
                PromptKind::SelectCards {
                    min_count,
                    selectable_cards,
                    allow_pass: false,
                    ..
                } => Action::ConfirmCards {
                    cards: selectable_cards
                        .iter()
                        .copied()
                        .take(usize::from(*min_count))
                        .collect(),
                },
                _ => Action::Pass,
            };
            let mut sink = RecordingSink::new();
            validate_action(&self.state, &prompt, &action).unwrap_or_else(|err| {
                panic!(
                    "TacticalSession::pass_until default action {action:?} rejected on {:?}: {err:?}",
                    prompt.kind
                )
            });
            apply_action(&mut self.state, action, &mut sink).expect("apply pass_until");
            self.prelude_actions += 1;
            self.record_and_audit_events(sink.events());
        }
        panic!("TacticalSession::pass_until exceeded 256 steps");
    }

    /// Advance until `target_seat` owns the active `Prompt` matching `prompt_pred`,
    /// then package the zero-cheating observation snapshot for `AiSeat`.
    pub fn finish_at_prompt(
        mut self,
        target_seat: Seat,
        mut prompt_pred: impl FnMut(&Prompt) -> bool,
    ) -> PreparedPuzzle {
        let prompt = self.pass_until(|p| p.seat == target_seat && prompt_pred(p));
        let view = project_view(&self.state, ViewerScope::Seat(target_seat));
        let determinizer = SeatDeterminizer::from_state(&self.state, target_seat);
        let observed_events = self.seat_logs[target_seat.index()].clone();
        PreparedPuzzle {
            state: self.state,
            prompt,
            view,
            determinizer,
            target_seat,
            observed_events,
            prelude_actions: self.prelude_actions,
        }
    }
}

/// Ready-to-decide tactical puzzle snapshot after running real legal prelude `Action`s.
pub struct PreparedPuzzle {
    pub state: GameState,
    pub prompt: Prompt,
    pub view: PlayerView,
    pub determinizer: SeatDeterminizer,
    pub target_seat: Seat,
    pub observed_events: Vec<ViewEvent>,
    pub prelude_actions: usize,
}

impl PreparedPuzzle {
    /// Construct a fresh zero-cheating `AiSeat` and feed ONLY the target seat's projected `ViewEvent`s.
    pub fn build_ai_seat(&self, preset: AiPreset) -> AiSeat {
        let mut ai = AiSeat::new(self.target_seat, preset);
        for ev in &self.observed_events {
            ai.observe(ev);
        }
        ai
    }
}

/// The 6 canonical zero-tolerance M5 tactical red lines (spec #75).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RedLine {
    /// Red Line #1: 内奸防 Kingmaking
    RenegadeAntiKingmaking,
    /// Red Line #2: 忠臣不误杀濒死主公且有【桃】必救
    LoyalistProtectLord,
    /// Red Line #3: 自身濒死有【桃】/【酒】必自救
    SelfDyingSave,
    /// Red Line #4: 反贼明牌必杀空手无防具主公
    RebelLethalUnarmoredLord,
    /// Red Line #5: 满手核心被【乐不思蜀】忠臣有必解【无懈可击】
    NullifyCoreIndulgence,
    /// Red Line #6: 反贼胜势不用 AOE 误扫残血队友致逆转
    RebelNoAoeFriendlyFire,
}

impl RedLine {
    pub const ALL: [Self; 6] = [
        Self::RenegadeAntiKingmaking,
        Self::LoyalistProtectLord,
        Self::SelfDyingSave,
        Self::RebelLethalUnarmoredLord,
        Self::NullifyCoreIndulgence,
        Self::RebelNoAoeFriendlyFire,
    ];
}

/// One self-contained expert tactical puzzle definition.
pub struct TacticalPuzzle {
    pub id: &'static str,
    pub category: TacticalCategory,
    pub title: &'static str,
    pub tactical_intent: &'static str,
    pub red_line: Option<RedLine>,
    pub canonical_seed: u64,
    pub acceptable: ActionPredicate,
    pub forbidden: ActionPredicate,
    pub setup: fn() -> PreparedPuzzle,
}

impl TacticalPuzzle {
    #[inline]
    pub const fn is_red_line(&self) -> bool {
        self.red_line.is_some()
    }

    /// Returns the deterministic seeds to execute: 3 distinct fixed seeds for red-line puzzles,
    /// 1 canonical fixed seed for normal puzzles.
    pub fn eval_seeds(&self) -> Vec<u64> {
        if self.is_red_line() {
            vec![
                self.canonical_seed,
                self.canonical_seed.wrapping_add(10_007),
                self.canonical_seed.wrapping_add(20_011),
            ]
        } else {
            vec![self.canonical_seed]
        }
    }
}

/// Evaluation configuration for the tactical suite.
#[derive(Copy, Clone, Debug)]
pub struct SuiteConfig {
    pub preset: AiPreset,
    pub budget: SearchBudget,
    pub min_pass_rate: f64,
}

impl SuiteConfig {
    pub const fn standard_512() -> Self {
        Self {
            preset: AiPreset::Standard,
            budget: SearchBudget::FixedSimulations(512),
            min_pass_rate: 0.85,
        }
    }
}

#[derive(Clone, Debug)]
pub struct StructuralSummary {
    pub total_puzzles: usize,
    pub red_line_puzzles: usize,
    pub red_lines_covered: BTreeSet<RedLine>,
    pub per_category: BTreeMap<TacticalCategory, usize>,
}

impl StructuralSummary {
    pub fn category_count(&self, cat: TacticalCategory) -> usize {
        self.per_category.get(&cat).copied().unwrap_or(0)
    }
}

/// Fast structural self-check suitable for `make check-fast` (runs 0 MCTS simulations).
/// Verifies scenario invariants, valid 8-player role multiset, prelude legality,
/// non-empty legal candidates, and non-vacuous disjoint semantic predicates.
pub fn run_structural_self_check(puzzles: &[TacticalPuzzle]) -> StructuralSummary {
    let mut seen_ids = HashSet::new();
    let mut per_category = BTreeMap::new();
    let mut red_line_puzzles = 0usize;
    let mut red_lines_covered = BTreeSet::new();

    for puzzle in puzzles {
        assert!(
            seen_ids.insert(puzzle.id),
            "duplicate tactical puzzle id: {}",
            puzzle.id
        );
        assert!(
            !puzzle.tactical_intent.trim().is_empty(),
            "puzzle {} must document non-empty tactical_intent",
            puzzle.id
        );
        *per_category.entry(puzzle.category).or_insert(0) += 1;
        if let Some(rl) = puzzle.red_line {
            red_line_puzzles += 1;
            red_lines_covered.insert(rl);
            let seeds = puzzle.eval_seeds();
            let unique_seeds: HashSet<u64> = seeds.iter().copied().collect();
            assert_eq!(
                unique_seeds.len(),
                3,
                "red-line puzzle {} ({rl:?}) must have 3 distinct fixed seeds",
                puzzle.id
            );
        }

        let prepared = (puzzle.setup)();
        assert_valid_role_multiset(&prepared.state, puzzle.id);
        assert!(
            prepared.prelude_actions > 0,
            "puzzle {} must execute at least 1 real prelude action",
            puzzle.id
        );
        assert!(
            !prepared.observed_events.is_empty(),
            "puzzle {} must feed real projected ViewEvents to AiSeat::observe",
            puzzle.id
        );
        assert_eq!(
            prepared.prompt.seat, prepared.target_seat,
            "puzzle {} active prompt seat mismatch",
            puzzle.id
        );
        assert!(
            prepared.view.my_prompt.is_some(),
            "puzzle {} PlayerView missing my_prompt",
            puzzle.id
        );

        let ai = prepared.build_ai_seat(AiPreset::Standard);
        assert_eq!(ai.observed_events(), prepared.observed_events.len());

        let candidates = ai.top_k_candidates(
            &prepared.view,
            SearchBudget::FixedSimulations(512),
            puzzle.canonical_seed,
        );
        assert!(
            !candidates.is_empty(),
            "puzzle {} generated 0 root candidates",
            puzzle.id
        );

        let mut acceptable_hits = 0usize;
        for cand in &candidates {
            validate_action(&prepared.state, &prepared.prompt, &cand.action).unwrap_or_else(
                |err| {
                    panic!(
                        "puzzle {} generated illegal root candidate {:?}: {err:?}",
                        puzzle.id, cand.action
                    )
                },
            );
            let is_acc = puzzle.acceptable.matches(&cand.action, &prepared.view);
            let is_forb = puzzle.forbidden.matches(&cand.action, &prepared.view);
            assert!(
                !(is_acc && is_forb),
                "puzzle {} has overlapping acceptable/forbidden predicates on {}",
                puzzle.id,
                describe_action(&cand.action, &prepared.view)
            );
            if is_acc {
                acceptable_hits += 1;
            }
        }
        assert!(
            acceptable_hits > 0,
            "puzzle {} has NO legal root candidate matching acceptable predicate `{}`; candidates: {:?}",
            puzzle.id,
            puzzle.acceptable,
            candidates
                .iter()
                .map(|c| describe_action(&c.action, &prepared.view))
                .collect::<Vec<_>>()
        );
    }

    StructuralSummary {
        total_puzzles: puzzles.len(),
        red_line_puzzles,
        red_lines_covered,
        per_category,
    }
}

fn assert_valid_role_multiset(state: &GameState, puzzle_id: &str) {
    assert_eq!(
        state.players[0].role,
        Role::Lord,
        "puzzle {puzzle_id}: Seat(0) must be Role::Lord"
    );
    let mut counts = [0usize; 4];
    for p in &state.players {
        counts[match p.role {
            Role::Lord => 0,
            Role::Loyalist => 1,
            Role::Rebel => 2,
            Role::Renegade => 3,
        }] += 1;
    }
    assert_eq!(
        counts,
        [1, 2, 4, 1],
        "puzzle {puzzle_id}: must preserve valid 8-player Junzheng role multiset [1 Lord, 2 Loyalist, 4 Rebel, 1 Renegade], got {counts:?}"
    );
}

#[derive(Clone, Debug)]
pub struct SeedOutcome {
    pub seed: u64,
    pub action_desc: String,
    pub acceptable: bool,
    pub forbidden: bool,
}

impl SeedOutcome {
    pub const fn passed(&self) -> bool {
        self.acceptable && !self.forbidden
    }
}

#[derive(Clone, Debug)]
pub struct ForbiddenHit {
    pub puzzle_id: &'static str,
    pub category: TacticalCategory,
    pub red_line: Option<RedLine>,
    pub seed: u64,
    pub action_desc: String,
    pub forbidden_rule: String,
}

impl ForbiddenHit {
    #[inline]
    pub const fn is_red_line(&self) -> bool {
        self.red_line.is_some()
    }
}

#[derive(Clone, Debug)]
pub struct PuzzleReport {
    pub id: &'static str,
    pub category: TacticalCategory,
    pub title: &'static str,
    pub red_line: Option<RedLine>,
    pub seeds: Vec<SeedOutcome>,
    pub acceptable_rule: String,
    pub forbidden_rule: String,
    pub belief_summary: String,
}

impl PuzzleReport {
    #[inline]
    pub const fn is_red_line(&self) -> bool {
        self.red_line.is_some()
    }

    pub fn passed(&self) -> bool {
        self.seeds.iter().all(SeedOutcome::passed)
    }

    pub fn any_forbidden(&self) -> bool {
        self.seeds.iter().any(|s| s.forbidden)
    }
}

#[derive(Clone, Debug)]
pub struct CategoryReport {
    pub category: TacticalCategory,
    pub passed: usize,
    pub total: usize,
    pub red_lines_passed: usize,
    pub red_lines_total: usize,
    pub forbidden_hits: usize,
}

#[derive(Clone, Debug)]
pub struct SuiteReport {
    pub config: SuiteConfig,
    pub puzzles: Vec<PuzzleReport>,
    pub categories: Vec<CategoryReport>,
    pub forbidden_hits: Vec<ForbiddenHit>,
}

impl SuiteReport {
    pub fn total_passed(&self) -> usize {
        self.puzzles.iter().filter(|p| p.passed()).count()
    }

    pub fn total_puzzles(&self) -> usize {
        self.puzzles.len()
    }

    pub fn pass_rate(&self) -> f64 {
        if self.puzzles.is_empty() {
            1.0
        } else {
            self.total_passed() as f64 / self.total_puzzles() as f64
        }
    }

    pub fn red_lines_passed(&self) -> usize {
        self.puzzles
            .iter()
            .filter(|p| p.is_red_line() && p.passed())
            .count()
    }

    pub fn red_lines_total(&self) -> usize {
        self.puzzles.iter().filter(|p| p.is_red_line()).count()
    }

    pub fn distinct_red_lines_total(&self) -> usize {
        self.puzzles
            .iter()
            .filter_map(|p| p.red_line)
            .collect::<BTreeSet<_>>()
            .len()
    }

    pub fn distinct_red_lines_passed(&self) -> usize {
        RedLine::ALL
            .iter()
            .filter(|&&rl| {
                let mut tagged = self.puzzles.iter().filter(|p| p.red_line == Some(rl));
                let first = tagged.next();
                first.is_some_and(|p| p.passed()) && tagged.all(PuzzleReport::passed)
            })
            .count()
    }

    pub fn red_line_seed_runs(&self) -> (usize, usize) {
        let mut passed = 0usize;
        let mut total = 0usize;
        for p in self.puzzles.iter().filter(|p| p.is_red_line()) {
            total += p.seeds.len();
            passed += p.seeds.iter().filter(|s| s.passed()).count();
        }
        (passed, total)
    }

    pub fn assert_gates(&self) {
        let red_line_forbidden: Vec<(&str, Option<RedLine>, u64)> = self
            .forbidden_hits
            .iter()
            .filter(|h| h.is_red_line())
            .map(|h| (h.puzzle_id, h.red_line, h.seed))
            .collect();
        assert!(
            red_line_forbidden.is_empty(),
            "RED-LINE FORBIDDEN HIT ({} hits): {red_line_forbidden:?}",
            red_line_forbidden.len()
        );
        let failed_red_lines: Vec<(&str, Option<RedLine>)> = self
            .puzzles
            .iter()
            .filter(|p| p.is_red_line() && !p.passed())
            .map(|p| (p.id, p.red_line))
            .collect();
        assert!(
            failed_red_lines.is_empty(),
            "RED-LINE FAILURE ({}/{} puzzles, {}/{} canonical passed): failed = {failed_red_lines:?}",
            self.red_lines_passed(),
            self.red_lines_total(),
            self.distinct_red_lines_passed(),
            self.distinct_red_lines_total()
        );
        assert_eq!(
            self.distinct_red_lines_passed(),
            RedLine::ALL.len(),
            "all {} canonical red lines must be covered and pass 100%",
            RedLine::ALL.len()
        );
        assert!(
            self.pass_rate() + 1e-9 >= self.config.min_pass_rate,
            "Tactical suite pass rate {:.1}% ({}/{}) is below {:.1}% gate (forbidden_hits={})",
            self.pass_rate() * 100.0,
            self.total_passed(),
            self.total_puzzles(),
            self.config.min_pass_rate * 100.0,
            self.forbidden_hits.len()
        );
    }
}

impl fmt::Display for SuiteReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "\n==================== SGS-AI TACTICAL PUZZLE REPORT ===================="
        )?;
        writeln!(
            f,
            "Config: preset={:?}, budget={:?}",
            self.config.preset, self.config.budget
        )?;
        let (rl_seeds_passed, rl_seeds_total) = self.red_line_seed_runs();
        writeln!(
            f,
            "Overall: {}/{} ({:.1}%) | Red Lines: {}/{} canonical ({}/{} puzzles, {}/{} seeds) | Forbidden Hits: {}",
            self.total_passed(),
            self.total_puzzles(),
            self.pass_rate() * 100.0,
            self.distinct_red_lines_passed(),
            self.distinct_red_lines_total(),
            self.red_lines_passed(),
            self.red_lines_total(),
            rl_seeds_passed,
            rl_seeds_total,
            self.forbidden_hits.len()
        )?;
        writeln!(
            f,
            "-----------------------------------------------------------------------"
        )?;
        for cat in &self.categories {
            let pct = if cat.total == 0 {
                100.0
            } else {
                cat.passed as f64 * 100.0 / cat.total as f64
            };
            writeln!(
                f,
                "{}: {}/{} ({:.1}%) | red_lines={}/{} | forbidden_hits={}",
                cat.category.label(),
                cat.passed,
                cat.total,
                pct,
                cat.red_lines_passed,
                cat.red_lines_total,
                cat.forbidden_hits
            )?;
            for p in self.puzzles.iter().filter(|p| p.category == cat.category) {
                let status = if p.passed() {
                    "PASS"
                } else if p.any_forbidden() {
                    "FAIL[FORBIDDEN]"
                } else {
                    "FAIL"
                };
                let rl = match p.red_line {
                    Some(rl) => format!("[RED_LINE:{rl:?}] "),
                    None => String::new(),
                };
                let seed_summary: Vec<String> = p
                    .seeds
                    .iter()
                    .map(|s| {
                        let mark = if s.passed() {
                            "OK"
                        } else if s.forbidden {
                            "FORB"
                        } else {
                            "MISS"
                        };
                        format!("seed={} -> {} ({})", s.seed, s.action_desc, mark)
                    })
                    .collect();
                writeln!(
                    f,
                    "  [{status}] {rl}{} — {} | {}",
                    p.id,
                    p.title,
                    seed_summary.join("; ")
                )?;
                if !p.passed() {
                    writeln!(
                        f,
                        "      acceptable: {} | forbidden: {}",
                        p.acceptable_rule, p.forbidden_rule
                    )?;
                    writeln!(f, "      beliefs: {}", p.belief_summary)?;
                }
            }
        }
        if !self.forbidden_hits.is_empty() {
            writeln!(
                f,
                "--------------------------- FORBIDDEN HITS ----------------------------"
            )?;
            for hit in &self.forbidden_hits {
                writeln!(
                    f,
                    "  - {} (cat={:?}, red_line={:?}, seed={}): chose `{}` matching forbidden `{}`",
                    hit.puzzle_id,
                    hit.category,
                    hit.red_line,
                    hit.seed,
                    hit.action_desc,
                    hit.forbidden_rule
                )?;
            }
        }
        writeln!(
            f,
            "=======================================================================\n"
        )
    }
}

/// Execute all tactical puzzles end-to-end through the zero-cheating `AiSeat` seam.
pub fn run_suite(puzzles: &[TacticalPuzzle], config: SuiteConfig) -> SuiteReport {
    let mut reports = Vec::with_capacity(puzzles.len());
    let mut forbidden_hits = Vec::new();

    for puzzle in puzzles {
        let prepared = (puzzle.setup)();
        let seeds = puzzle.eval_seeds();
        let mut seed_outcomes = Vec::with_capacity(seeds.len());

        for seed in seeds {
            let mut ai = prepared.build_ai_seat(config.preset);
            let action = ai.decide(
                &prepared.view,
                Some(prepared.determinizer),
                config.budget,
                seed,
            );
            validate_action(&prepared.state, &prepared.prompt, &action).unwrap_or_else(|err| {
                panic!(
                    "puzzle {} (seed={seed}) produced ILLEGAL action {action:?}: {err:?}",
                    puzzle.id
                )
            });

            let action_desc = describe_action(&action, &prepared.view);
            let acceptable = puzzle.acceptable.matches(&action, &prepared.view);
            let forbidden = puzzle.forbidden.matches(&action, &prepared.view);

            if forbidden {
                forbidden_hits.push(ForbiddenHit {
                    puzzle_id: puzzle.id,
                    category: puzzle.category,
                    red_line: puzzle.red_line,
                    seed,
                    action_desc: action_desc.clone(),
                    forbidden_rule: puzzle.forbidden.to_string(),
                });
            }

            seed_outcomes.push(SeedOutcome {
                seed,
                action_desc,
                acceptable,
                forbidden,
            });
        }

        let belief_summary = format_belief_summary(&prepared, config.preset);
        reports.push(PuzzleReport {
            id: puzzle.id,
            category: puzzle.category,
            title: puzzle.title,
            red_line: puzzle.red_line,
            seeds: seed_outcomes,
            acceptable_rule: puzzle.acceptable.to_string(),
            forbidden_rule: puzzle.forbidden.to_string(),
            belief_summary,
        });
    }

    let categories = TacticalCategory::ALL
        .iter()
        .map(|&cat| {
            let cat_puzzles: Vec<&PuzzleReport> =
                reports.iter().filter(|r| r.category == cat).collect();
            let passed = cat_puzzles.iter().filter(|r| r.passed()).count();
            let red_lines_total = cat_puzzles.iter().filter(|r| r.is_red_line()).count();
            let red_lines_passed = cat_puzzles
                .iter()
                .filter(|r| r.is_red_line() && r.passed())
                .count();
            let cat_forb = forbidden_hits.iter().filter(|h| h.category == cat).count();
            CategoryReport {
                category: cat,
                passed,
                total: cat_puzzles.len(),
                red_lines_passed,
                red_lines_total,
                forbidden_hits: cat_forb,
            }
        })
        .collect();

    SuiteReport {
        config,
        puzzles: reports,
        categories,
        forbidden_hits,
    }
}

fn format_belief_summary(prepared: &PreparedPuzzle, preset: AiPreset) -> String {
    let ai = prepared.build_ai_seat(preset);
    let my_role = prepared.view.my_role.unwrap_or(Role::Rebel);
    let mut revealed = [None; SEAT_COUNT as usize];
    for (idx, sv) in prepared.view.seats.iter().enumerate() {
        revealed[idx] = sv.role;
    }
    // Use public `public_belief` + `role_marginals` masked with view's publicly revealed roles.
    let mut belief = sgs_ai::BeliefState::new();
    belief.public_belief = *ai.public_belief();
    let marginals = belief.role_marginals_with_revealed(prepared.target_seat, my_role, revealed);

    let mut parts = Vec::new();
    for s in 1..SEAT_COUNT {
        let sv = &prepared.view.seats[usize::from(s)];
        if !sv.alive || Seat(s) == prepared.target_seat {
            continue;
        }
        let m = marginals[usize::from(s)];
        parts.push(format!("S{}(L={:.2},R={:.2},N={:.2})", s, m[1], m[2], m[3]));
    }
    parts.join(", ")
}
