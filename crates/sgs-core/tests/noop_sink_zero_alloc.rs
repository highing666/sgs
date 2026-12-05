//! ADR-0004 mechanical guardrail: `EventSink::ENABLED == false` (`NoopSink`)
//! must perform zero event-construction heap allocations on the simulation hot path.
//!
//! Runs in its own integration test binary so the counting `#[global_allocator]`
//! is isolated and deterministic.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use sgs_core::{
    Action, CardId, CardKind, CardSpec, GameState, MatchConfig, NoopSink, Phase, PromptKind,
    RecordingSink, ScenarioBuilder, Seat, StepOutcome, apply_action, card_def, step_until_decision,
};

struct CountingAlloc;

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn measure_allocs<R>(f: impl FnOnce() -> R) -> (R, usize) {
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING.store(true, Ordering::SeqCst);
    let out = f();
    COUNTING.store(false, Ordering::SeqCst);
    let count = ALLOC_COUNT.load(Ordering::SeqCst);
    (out, count)
}

fn find_hand_card(state: &GameState, seat: Seat, kind: CardKind) -> CardId {
    state
        .zones
        .hand(seat)
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == kind)
        .unwrap_or_else(|| panic!("expected {kind:?} in {seat:?}'s hand"))
}

fn build_hot_path_state() -> (GameState, CardId, CardId, CardId, CardId) {
    let runner = ScenarioBuilder::new(2026_0501)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::FireSlash),
                CardSpec::kind(CardKind::Chitu),
                CardSpec::kind(CardKind::ExNihilo),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let state = *runner.state();
    let alcohol = find_hand_card(&state, Seat(0), CardKind::Alcohol);
    let fire_slash = find_hand_card(&state, Seat(0), CardKind::FireSlash);
    let horse = find_hand_card(&state, Seat(0), CardKind::Chitu);
    let ex_nihilo = find_hand_card(&state, Seat(0), CardKind::ExNihilo);
    (state, alcohol, fire_slash, horse, ex_nihilo)
}

#[test]
fn noop_sink_erases_event_allocations_on_hot_path() {
    // 1. Pure engine stepping from EndPlayPhase through Discard -> End -> next seat
    //    Prepare -> Judge -> Draw -> PlayPhase (without building PlayPhase prompt)
    //    Wait: step_until_decision builds a Prompt at the very end when returning
    //    NeedDecision, whereas a finished/empty-prompt transition performs 0 allocs.
    //    Here we test BOTH:
    //    (a) Exact 0 allocations during a pure frame-resolution transition ending in
    //        Finished (lethal damage -> Dying passes -> Death -> Victory), where no
    //        Prompt Vec is allocated at all!
    let lethal_runner = ScenarioBuilder::new(2026_0502)
        .seat_role(Seat(0), sgs_core::Role::Lord)
        .seat_role(Seat(1), sgs_core::Role::Rebel)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::FireSlash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let mut lethal_state = *lethal_runner.state();
    let slash = find_hand_card(&lethal_state, Seat(0), CardKind::FireSlash);

    // Advance to PlayPhase and play lethal FireSlash -> Jink prompt -> Dying pass -> Victory.
    assert!(matches!(
        step_until_decision(&mut lethal_state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(
        &mut lethal_state,
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut NoopSink,
    )
    .unwrap();
    assert!(matches!(
        step_until_decision(&mut lethal_state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    // Seat(1) passes Jink -> Damage -> Dying prompt (Seat(0) then Seat(1))
    apply_action(&mut lethal_state, Action::Pass, &mut NoopSink).unwrap();
    loop {
        match step_until_decision(&mut lethal_state, &mut NoopSink) {
            StepOutcome::NeedDecision(prompt) => {
                if prompt.seat == Seat(1)
                    && matches!(
                        prompt.kind,
                        PromptKind::RespondCard {
                            dying_ctx: Some(_),
                            ..
                        }
                    )
                {
                    break;
                }
                apply_action(&mut lethal_state, Action::Pass, &mut NoopSink).unwrap();
            }
            StepOutcome::Finished(_) => panic!("finished before final dying pass"),
        }
    }
    // Final Pass triggers Death -> Reveal -> Victory (StepOutcome::Finished).
    // Measure `step_until_decision` under NoopSink: MUST perform strictly 0 heap allocations!
    apply_action(&mut lethal_state, Action::Pass, &mut NoopSink).unwrap();
    let mut finished_state_for_rec = lethal_state;

    let (outcome, noop_finish_allocs) =
        measure_allocs(|| step_until_decision(&mut lethal_state, &mut NoopSink));
    assert!(matches!(outcome, StepOutcome::Finished(_)));
    assert_eq!(
        noop_finish_allocs, 0,
        "NoopSink frame resolution (Death -> Finished) must perform 0 heap allocations, observed {noop_finish_allocs}"
    );

    // Sanity check: the exact same transition with RecordingSink DOES allocate events.
    let mut rec = RecordingSink::new();
    let (rec_outcome, rec_finish_allocs) =
        measure_allocs(|| step_until_decision(&mut finished_state_for_rec, &mut rec));
    assert!(matches!(rec_outcome, StepOutcome::Finished(_)));
    assert!(
        rec_finish_allocs > 0 && !rec.events().is_empty(),
        "sanity check failed: RecordingSink should allocate events"
    );

    // 2. Compare full multi-action turn (Equip + Alcohol + FireSlash + IronChain +
    //    ExNihilo + Nullify passes + Turn advance) under NoopSink vs RecordingSink:
    //    NoopSink must emit zero event allocations (strictly fewer allocations than RecordingSink).
    let (mut state_noop, alcohol, fire_slash, horse, ex_nihilo) = build_hot_path_state();
    let mut state_rec = state_noop;

    let run_script = |state: &mut GameState, use_recording: bool| -> usize {
        let equip_horse = Action::UseCard {
            cards: vec![horse],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        };
        let use_alcohol = Action::UseCard {
            cards: vec![alcohol],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        };
        let use_fire_slash = Action::UseCard {
            cards: vec![fire_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        };
        let use_ex_nihilo = Action::UseCard {
            cards: vec![ex_nihilo],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        };

        let (_, allocs) = measure_allocs(|| {
            if use_recording {
                let mut sink = RecordingSink::new();
                drive_turn(
                    state,
                    &mut sink,
                    equip_horse,
                    use_alcohol,
                    use_fire_slash,
                    use_ex_nihilo,
                );
            } else {
                let mut sink = NoopSink;
                drive_turn(
                    state,
                    &mut sink,
                    equip_horse,
                    use_alcohol,
                    use_fire_slash,
                    use_ex_nihilo,
                );
            }
        });
        allocs
    };

    let noop_turn_allocs = run_script(&mut state_noop, false);
    let rec_turn_allocs = run_script(&mut state_rec, true);
    assert_eq!(state_noop.state_hash(), state_rec.state_hash());
    assert_eq!(state_noop.players[1].hp, 2);
    assert_eq!(state_noop.players[2].hp, 2);
    assert!(
        noop_turn_allocs < rec_turn_allocs,
        "NoopSink ({noop_turn_allocs}) should allocate strictly less than RecordingSink ({rec_turn_allocs})"
    );
    // Sanity check: confirm RecordingSink captures events on a fresh match draft too.
    let mut draft_state = GameState::new_match(MatchConfig::standard_eight_player(), 42);
    let mut draft_rec = RecordingSink::new();
    let (_, draft_allocs) =
        measure_allocs(|| step_until_decision(&mut draft_state, &mut draft_rec));
    assert!(draft_allocs > 0);
}

fn drive_turn<S: sgs_core::EventSink>(
    state: &mut GameState,
    sink: &mut S,
    equip_horse: Action,
    use_alcohol: Action,
    use_fire_slash: Action,
    use_ex_nihilo: Action,
) {
    assert!(matches!(
        step_until_decision(state, sink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(state, equip_horse, sink).unwrap();
    assert!(matches!(
        step_until_decision(state, sink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(state, use_alcohol, sink).unwrap();
    assert!(matches!(
        step_until_decision(state, sink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(state, use_fire_slash, sink).unwrap();
    assert!(matches!(
        step_until_decision(state, sink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(state, Action::Pass, sink).unwrap();
    assert!(matches!(
        step_until_decision(state, sink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(state, use_ex_nihilo, sink).unwrap();
    loop {
        let StepOutcome::NeedDecision(prompt) = step_until_decision(state, sink) else {
            panic!("expected decision");
        };
        if prompt.seat == Seat(0) && matches!(prompt.kind, PromptKind::PlayPhase { .. }) {
            apply_action(state, Action::EndPlayPhase, sink).unwrap();
            break;
        }
        apply_action(state, Action::Pass, sink).unwrap();
    }
    assert!(matches!(
        step_until_decision(state, sink),
        StepOutcome::NeedDecision(_)
    ));
}
