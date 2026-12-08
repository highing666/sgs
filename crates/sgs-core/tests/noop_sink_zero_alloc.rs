//! ADR-0004 mechanical guardrail: `EventSink::ENABLED == false` (`NoopSink`)
//! must perform zero event-construction heap allocations on the simulation hot path.
//!
//! Runs in its own integration test binary so the counting `#[global_allocator]`
//! is isolated and deterministic.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use sgs_core::{
    Action, CardId, CardKind, CardSpec, EquipSlot, GameState, GeneralId, HiddenHandSlot,
    MatchConfig, NoopSink, Phase, PromptKind, RecordingSink, Role, ScenarioBuilder, Seat, SkillId,
    StepOutcome, Suit, ZoneCardPick, apply_action, card_def, step_until_decision, validate_action,
};

struct CountingAlloc;

static ZERO_ALLOC_LOCK: Mutex<()> = Mutex::new(());
static COUNTING_THREAD: AtomicUsize = AtomicUsize::new(0);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

#[cfg(unix)]
#[inline]
fn current_thread_tag() -> usize {
    unsafe extern "C" {
        fn pthread_self() -> usize;
    }
    // SAFETY: POSIX `pthread_self()` is async-signal-safe, lock-free, and never allocates.
    unsafe { pthread_self() }
}

#[cfg(not(unix))]
#[inline]
fn current_thread_tag() -> usize {
    1
}

#[inline]
fn record_alloc_if_measuring() {
    let target = COUNTING_THREAD.load(Ordering::Relaxed);
    if target != 0 && target == current_thread_tag() {
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_alloc_if_measuring();
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_alloc_if_measuring();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_alloc_if_measuring();
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

struct CountingResetGuard;

impl Drop for CountingResetGuard {
    fn drop(&mut self) {
        COUNTING_THREAD.store(0, Ordering::SeqCst);
    }
}

fn measure_allocs<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let _lock = ZERO_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    let _reset = CountingResetGuard;
    COUNTING_THREAD.store(current_thread_tag(), Ordering::SeqCst);
    let out = f();
    COUNTING_THREAD.store(0, Ordering::SeqCst);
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

#[test]
fn noop_sink_erases_event_allocations_on_request_card_apply_action() {
    // Regression guardrail: `apply_action` on `RequestCard` (`RespondKind::Use` for both
    // `Jink` and `Collateral` `Slash` with `target_seat = Some(...)`) must perform strictly
    // 0 heap allocations under `NoopSink` (catching any eager `Vec` constructed outside
    // `sink.emit_with(|| ...)`).
    let runner = ScenarioBuilder::new(2026_0503)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::ZhugeCrossbow))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Collateral)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let mut state = *runner.state();
    let collateral = find_hand_card(&state, Seat(0), CardKind::Collateral);
    let slash = find_hand_card(&state, Seat(1), CardKind::Slash);
    let jink = find_hand_card(&state, Seat(2), CardKind::Jink);

    // Drive Collateral -> Nullify passes -> Seat(1) Slash RequestCard (`RespondKind::Use`, `target_seat = Some(Seat(2))`).
    assert!(matches!(
        step_until_decision(&mut state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(
        &mut state,
        Action::UseCard {
            cards: vec![collateral],
            targets: vec![Seat(1), Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut NoopSink,
    )
    .unwrap();
    loop {
        let StepOutcome::NeedDecision(prompt) = step_until_decision(&mut state, &mut NoopSink)
        else {
            panic!("expected prompt");
        };
        if prompt.seat == Seat(1)
            && matches!(
                prompt.kind,
                PromptKind::RespondCard {
                    nullify_ctx: None,
                    ..
                }
            )
        {
            break;
        }
        apply_action(&mut state, Action::Pass, &mut NoopSink).unwrap();
    }

    // Measure `apply_action` for Seat(1) submitting Slash (`RespondKind::Use` with `target_seat = Some(Seat(2))`).
    let mut state_rec = state;
    let submit_slash = Action::SubmitResponse {
        cards: vec![slash],
        as_card: None,
        skill_id: None,
    };
    let (res, noop_slash_allocs) =
        measure_allocs(|| apply_action(&mut state, submit_slash, &mut NoopSink));
    res.expect("valid Collateral Slash response");
    assert_eq!(
        noop_slash_allocs, 0,
        "apply_action(SubmitResponse Slash) under NoopSink must allocate 0 times, observed {noop_slash_allocs}"
    );

    let submit_slash_rec = Action::SubmitResponse {
        cards: vec![slash],
        as_card: None,
        skill_id: None,
    };
    let mut rec = RecordingSink::new();
    let (res_rec, rec_slash_allocs) =
        measure_allocs(|| apply_action(&mut state_rec, submit_slash_rec, &mut rec));
    res_rec.expect("valid Collateral Slash response (rec)");
    assert!(
        rec_slash_allocs > 0 && !rec.events().is_empty(),
        "RecordingSink should allocate CardUsed event on Collateral Slash response"
    );

    // Advance to Seat(2)'s Jink RequestCard (`RespondKind::Use`) and assert strictly 0 allocs under NoopSink.
    assert!(matches!(
        step_until_decision(&mut state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    let submit_jink = Action::SubmitResponse {
        cards: vec![jink],
        as_card: None,
        skill_id: None,
    };
    let (jink_res, noop_jink_allocs) =
        measure_allocs(|| apply_action(&mut state, submit_jink, &mut NoopSink));
    jink_res.expect("valid Jink response");
    assert_eq!(
        noop_jink_allocs, 0,
        "apply_action(SubmitResponse Jink) under NoopSink must allocate 0 times, observed {noop_jink_allocs}"
    );
}

#[test]
fn noop_sink_erases_event_allocations_with_all_general_skills_enabled() {
    // 1. All 8 seats assigned real generals across Wei/Shu/Wu/Qun with `general_skills_enabled_mask == 0xFF`.
    //    Verify strictly 0 heap allocations on:
    //    (a) `apply_action(UseCard)` with general conversion skill (界关羽【武圣】),
    //    (b) `apply_action(SubmitResponse)` with general conversion skill (界甄姬【倾国】),
    //    (c) `step_until_decision` resolving Death -> MatchFinished with all general triggers scanned.
    let runner_conv = ScenarioBuilder::new(2026_0510)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GeneralId(9)) // 界关羽 (Wusheng)
        .seat_general(Seat(1), GeneralId(4)) // 界甄姬 (Qingguo)
        .seat_general(Seat(2), GeneralId(0)) // 界曹操
        .seat_general(Seat(3), GeneralId(1)) // 界司马懿
        .seat_general(Seat(4), GeneralId(19)) // 界黄盖
        .seat_general(Seat(5), GeneralId(22)) // 界陆逊
        .seat_general(Seat(6), GeneralId(26)) // 标华佗
        .seat_general(Seat(7), GeneralId(31)) // 贾诩
        .enable_all_general_skills()
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 1, 3)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::kind(CardKind::FireSlash),
            ],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let mut state = *runner_conv.state();
    assert_eq!(state.general_skills_enabled_mask, 0xFF);
    let red_jink = find_hand_card(&state, Seat(0), CardKind::Jink);
    let black_slash = find_hand_card(&state, Seat(1), CardKind::Slash);

    // Advance to PlayPhase
    assert!(matches!(
        step_until_decision(&mut state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));

    // (a) Measure `apply_action` for 界关羽【武圣】 converting red Jink -> Slash under NoopSink
    let wusheng_action = Action::UseCard {
        cards: vec![red_jink],
        targets: vec![Seat(1)],
        as_card: Some(CardKind::Slash),
        recast: false,
        skill_id: Some(SkillId::Wusheng),
    };
    let mut state_ws_rec = state;
    let (ws_res, ws_noop_allocs) =
        measure_allocs(|| apply_action(&mut state, wusheng_action, &mut NoopSink));
    ws_res.expect("valid Wusheng conversion");
    assert_eq!(
        ws_noop_allocs, 0,
        "apply_action(Wusheng UseCard) under NoopSink with 32 generals enabled must allocate 0 times, observed {ws_noop_allocs}"
    );
    let mut rec_ws = RecordingSink::new();
    let (_, ws_rec_allocs) = measure_allocs(|| {
        apply_action(
            &mut state_ws_rec,
            Action::UseCard {
                cards: vec![red_jink],
                targets: vec![Seat(1)],
                as_card: Some(CardKind::Slash),
                recast: false,
                skill_id: Some(SkillId::Wusheng),
            },
            &mut rec_ws,
        )
        .unwrap()
    });
    assert!(ws_rec_allocs > 0 && !rec_ws.events().is_empty());

    // Advance to Seat(1) Jink prompt
    assert!(matches!(
        step_until_decision(&mut state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));

    // (b) Measure `apply_action` for 界甄姬【倾国】 converting black Slash -> Jink under NoopSink
    let qingguo_action = Action::SubmitResponse {
        cards: vec![black_slash],
        as_card: Some(CardKind::Jink),
        skill_id: Some(SkillId::Qingguo),
    };
    let (qg_res, qg_noop_allocs) =
        measure_allocs(|| apply_action(&mut state, qingguo_action, &mut NoopSink));
    qg_res.expect("valid Qingguo conversion");
    assert_eq!(
        qg_noop_allocs, 0,
        "apply_action(Qingguo SubmitResponse) under NoopSink with 32 generals enabled must allocate 0 times, observed {qg_noop_allocs}"
    );

    // (c) Now finish Seat(1) with a lethal Slash and assert strictly 0 heap allocations on
    //     `step_until_decision` resolving Death -> MatchFinished with `general_skills_enabled_mask == 0xFF`!
    let runner_lethal = ScenarioBuilder::new(2026_0511)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GeneralId(0)) // 界曹操
        .seat_general(Seat(1), GeneralId(6)) // 曹丕
        .enable_all_general_skills()
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 1, 3)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::FireSlash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let mut lethal_state = *runner_lethal.state();
    assert_eq!(lethal_state.general_skills_enabled_mask, 0xFF);
    let fslash = find_hand_card(&lethal_state, Seat(0), CardKind::FireSlash);
    assert!(matches!(
        step_until_decision(&mut lethal_state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(
        &mut lethal_state,
        Action::UseCard {
            cards: vec![fslash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut NoopSink,
    )
    .unwrap();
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
    apply_action(&mut lethal_state, Action::Pass, &mut NoopSink).unwrap();
    let mut lethal_rec = lethal_state;
    let (outcome, death_noop_allocs) =
        measure_allocs(|| step_until_decision(&mut lethal_state, &mut NoopSink));
    assert!(matches!(outcome, StepOutcome::Finished(_)));
    assert_eq!(
        death_noop_allocs, 0,
        "NoopSink Death -> Finished with all general skills enabled must perform 0 heap allocations, observed {death_noop_allocs}"
    );
    let mut rec_death = RecordingSink::new();
    let (rec_outcome, death_rec_allocs) =
        measure_allocs(|| step_until_decision(&mut lethal_rec, &mut rec_death));
    assert!(matches!(rec_outcome, StepOutcome::Finished(_)));
    assert!(death_rec_allocs > 0 && !rec_death.events().is_empty());

    // 2. Compare full hot-path turn with `general_skills_enabled_mask == 0xFF` across all 8 seats
    //    (NoopSink vs RecordingSink): bit-exact state_hash and strictly fewer allocations under NoopSink.
    let (mut state_noop, alcohol, fire_slash, horse, ex_nihilo) = build_hot_path_state();
    state_noop.general_skills_enabled_mask = 0xFF;
    let mut state_rec = state_noop;
    let (_, noop_allocs) = measure_allocs(|| {
        let mut sink = NoopSink;
        drive_turn_with_skills(
            &mut state_noop,
            &mut sink,
            horse,
            alcohol,
            fire_slash,
            ex_nihilo,
        );
    });
    let (_, rec_allocs) = measure_allocs(|| {
        let mut sink = RecordingSink::new();
        drive_turn_with_skills(
            &mut state_rec,
            &mut sink,
            horse,
            alcohol,
            fire_slash,
            ex_nihilo,
        );
    });
    assert_eq!(state_noop.state_hash(), state_rec.state_hash());
    assert!(
        noop_allocs < rec_allocs,
        "NoopSink ({noop_allocs}) with 32 generals enabled must allocate strictly less than RecordingSink ({rec_allocs})"
    );
}

fn drive_turn_with_skills<S: sgs_core::EventSink>(
    state: &mut GameState,
    sink: &mut S,
    horse: CardId,
    alcohol: CardId,
    fire_slash: CardId,
    ex_nihilo: CardId,
) {
    let script = [
        Action::UseCard {
            cards: vec![horse],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        Action::UseCard {
            cards: vec![alcohol],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        Action::UseCard {
            cards: vec![fire_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        Action::UseCard {
            cards: vec![ex_nihilo],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        Action::EndPlayPhase,
    ];
    let mut idx = 0usize;
    for _ in 0..64 {
        let StepOutcome::NeedDecision(prompt) = step_until_decision(state, sink) else {
            break;
        };
        if matches!(prompt.kind, PromptKind::PlayPhase { .. }) {
            if prompt.seat == Seat(0) && idx < script.len() {
                apply_action(state, script[idx].clone(), sink).unwrap();
                idx += 1;
            } else {
                break;
            }
        } else {
            apply_action(state, Action::Pass, sink).unwrap();
        }
    }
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

#[test]
fn decision_validate_and_choose_zone_pick_are_zero_alloc() {
    // Public-seam zero-allocation guardrail for the unified `Decision` seam:
    // 1. `ChooseZoneCard` (`Dismantlement`) across Hand / Equip / Judge zones:
    //    `validate_action` and `apply_action` (consuming `ValidatedPick`) must allocate 0 times.
    // 2. `Phase::Discard` (`SelectCards` with `CardPool::hand_matching`):
    //    `validate_action` on a valid `ConfirmCards` must allocate 0 times.
    let runner = ScenarioBuilder::new(2026_0509)
        .seat_hp(Seat(0), 2, 4)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu))
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .start_at(Seat(0), Phase::Play)
        .build();
    let mut state = *runner.state();
    let dismantlement = find_hand_card(&state, Seat(0), CardKind::Dismantlement);

    assert!(matches!(
        step_until_decision(&mut state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(
        &mut state,
        Action::UseCard {
            cards: vec![dismantlement],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut NoopSink,
    )
    .unwrap();

    // Advance past Nullify passes to ChooseZoneCard prompt for Seat(0).
    let zone_prompt = loop {
        let StepOutcome::NeedDecision(prompt) = step_until_decision(&mut state, &mut NoopSink)
        else {
            panic!("expected prompt");
        };
        if matches!(prompt.kind, PromptKind::ChooseZoneCard { .. }) {
            break prompt;
        }
        apply_action(&mut state, Action::Pass, &mut NoopSink).unwrap();
    };

    // Test zero-alloc validate_action and apply_action for all three zone pick variants
    // on clones of the exact `ChooseZoneCard` state.
    for pick in [
        ZoneCardPick::Hand {
            slot: HiddenHandSlot(0),
        },
        ZoneCardPick::Equip {
            slot: EquipSlot::OffensiveHorse,
        },
        ZoneCardPick::Judge { index: 0 },
    ] {
        let mut branch = state;
        let action = Action::PickZoneCard { pick };
        let (val_res, val_allocs) =
            measure_allocs(|| validate_action(&branch, &zone_prompt, &action));
        val_res.unwrap_or_else(|e| panic!("expected valid pick {pick:?}: {e:?}"));
        assert_eq!(
            val_allocs, 0,
            "validate_action(ChooseZoneCard {pick:?}) must allocate 0 times, observed {val_allocs}"
        );

        let (apply_res, apply_allocs) =
            measure_allocs(|| apply_action(&mut branch, action, &mut NoopSink));
        apply_res.unwrap_or_else(|e| panic!("expected apply_action ok for {pick:?}: {e:?}"));
        assert_eq!(
            apply_allocs, 0,
            "apply_action(ChooseZoneCard {pick:?}) under NoopSink must allocate 0 times, observed {apply_allocs}"
        );
    }

    // Apply the equip pick on the main state and advance to Seat(0)'s Discard phase (hp=2, hand=3).
    apply_action(
        &mut state,
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::OffensiveHorse,
            },
        },
        &mut NoopSink,
    )
    .unwrap();
    assert!(matches!(
        step_until_decision(&mut state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(&mut state, Action::EndPlayPhase, &mut NoopSink).unwrap();
    let StepOutcome::NeedDecision(discard_prompt) = step_until_decision(&mut state, &mut NoopSink)
    else {
        panic!("expected discard prompt");
    };
    assert!(matches!(
        discard_prompt.kind,
        PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            ..
        }
    ));
    let discard_card = state.zones.hand(Seat(0))[0];
    let discard_action = Action::ConfirmCards {
        cards: vec![discard_card],
    };
    let (val_res, val_allocs) =
        measure_allocs(|| validate_action(&state, &discard_prompt, &discard_action));
    val_res.expect("valid discard action");
    assert_eq!(
        val_allocs, 0,
        "validate_action(Phase::Discard) must allocate 0 times, observed {val_allocs}"
    );
}

#[test]
fn skill_action_qiaobian_validated_pick_and_decision_validation_are_zero_alloc() {
    // Public-seam TDD guardrail for #48 (`Frame::SkillAction` migrated onto `Decision` + `ValidatedPick`):
    // Seat(0) = Zhang He (`Qiaobian`) with Indulgence already in Seat(0)'s JudgeZone;
    // Seat(1) has [0: Indulgence (unmovable!), 1: SupplyShortage (movable to Seat(0)!)] + Chitu equip.
    // Seats 2..8 are dead so ONLY Seat(0) can receive cards moved from Seat(1).
    let mut b = ScenarioBuilder::new(2026_0548)
        .seat_general(Seat(0), GeneralId(7)) // 张郃 (Qiaobian)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .seat_judge(Seat(1), CardSpec::kind(CardKind::SupplyShortage), None)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu));
    for s in 2..8 {
        b = b.seat_dead(Seat(s));
    }
    let runner = b.start_at(Seat(0), Phase::Play).build();
    let mut state = *runner.state();
    let ss_on_1 = state.zones.judge_zone(Seat(1))[1].card_id;
    let slash_on_0 = find_hand_card(&state, Seat(0), CardKind::Slash);

    // 1. Trigger Qiaobian -> discard 1 hand card -> select Seat(1) as move source -> QiaobianMovePickCard.
    assert!(matches!(
        step_until_decision(&mut state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(
        &mut state,
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian,
        },
        &mut NoopSink,
    )
    .unwrap();
    assert!(matches!(
        step_until_decision(&mut state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(
        &mut state,
        Action::ConfirmCards {
            cards: vec![slash_on_0],
        },
        &mut NoopSink,
    )
    .unwrap();
    assert!(matches!(
        step_until_decision(&mut state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(
        &mut state,
        Action::ConfirmTargets {
            targets: vec![Seat(1)],
        },
        &mut NoopSink,
    )
    .unwrap();

    let StepOutcome::NeedDecision(pick_prompt) = step_until_decision(&mut state, &mut NoopSink)
    else {
        panic!("expected QiaobianMovePickCard prompt");
    };
    assert!(matches!(
        pick_prompt.kind,
        PromptKind::ChooseZoneCard { .. }
    ));

    // 2. Live-state truth check: once `Frame::SkillAction` routes through `Decision`,
    //    `validate_action` validates strictly against live `GameState` (not a detached/altered Prompt DTO).
    let mut altered_prompt = pick_prompt.clone();
    if let PromptKind::ChooseZoneCard { judge_zone, .. } = &mut altered_prompt.kind {
        judge_zone.clear();
    }
    let pick_judge_0 = Action::PickZoneCard {
        pick: ZoneCardPick::Judge { index: 0 },
    };
    assert!(
        validate_action(&state, &altered_prompt, &pick_judge_0).is_ok(),
        "Frame::SkillAction validate_action must validate against live Decision truth"
    );

    // 3. Zero-allocation check on both filtered Judge pick (index 0 -> SupplyShortage) and Equip pick.
    for pick in [
        ZoneCardPick::Judge { index: 0 },
        ZoneCardPick::Equip {
            slot: EquipSlot::OffensiveHorse,
        },
    ] {
        let mut branch = state;
        let action = Action::PickZoneCard { pick };
        let (val_res, val_allocs) =
            measure_allocs(|| validate_action(&branch, &pick_prompt, &action));
        val_res.unwrap_or_else(|e| panic!("expected valid Qiaobian pick {pick:?}: {e:?}"));
        assert_eq!(
            val_allocs, 0,
            "validate_action(QiaobianMovePickCard {pick:?}) must allocate 0 times, observed {val_allocs}"
        );
        let (apply_res, apply_allocs) =
            measure_allocs(|| apply_action(&mut branch, action, &mut NoopSink));
        apply_res.unwrap_or_else(|e| panic!("expected apply_action ok for {pick:?}: {e:?}"));
        assert_eq!(
            apply_allocs, 0,
            "apply_action(QiaobianMovePickCard {pick:?}) must allocate 0 times, observed {apply_allocs}"
        );
    }

    // 4. Applying filtered Judge index 0 moves SupplyShortage (NOT unmovable Indulgence) to Seat(0).
    apply_action(&mut state, pick_judge_0, &mut NoopSink).unwrap();
    assert!(matches!(
        step_until_decision(&mut state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(
        &mut state,
        Action::ConfirmTargets {
            targets: vec![Seat(0)],
        },
        &mut NoopSink,
    )
    .unwrap();
    let _ = step_until_decision(&mut state, &mut NoopSink);
    assert!(
        state
            .zones
            .judge_zone(Seat(0))
            .iter()
            .any(|jc| jc.card_id == ss_on_1),
        "filtered Judge index 0 must resolve via ValidatedPick to SupplyShortage and move it to Seat(0)"
    );
}

#[test]
fn sim_world_sample_accessors_and_noop_rollout_are_zero_alloc() {
    use sgs_core::{
        GameRng, HandNegEvidence, MatchResult, MatchStatus, SeatDeterminizer, SpecialPileKind,
        ViewerScope, project_view,
    };

    let runner = ScenarioBuilder::new(2026_0680)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::FireSlash)])
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu))
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .start_at(Seat(0), Phase::Play)
        .build();
    let mut truth = *runner.state();
    let slash = find_hand_card(&truth, Seat(0), CardKind::FireSlash);
    assert!(matches!(
        step_until_decision(&mut truth, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));

    let det = SeatDeterminizer::from_state(&truth, Seat(0));
    let sampled_roles = [
        Role::Lord,
        Role::Rebel,
        Role::Loyalist,
        Role::Loyalist,
        Role::Rebel,
        Role::Rebel,
        Role::Rebel,
        Role::Renegade,
    ];
    let mut rng = GameRng::from_u64_seed(2026_0681);

    // 1. Sampling SimWorld must perform 0 heap allocations.
    let (mut world, sample_allocs) =
        measure_allocs(|| det.sample(sampled_roles, &HandNegEvidence::default(), &mut rng));
    assert_eq!(
        sample_allocs, 0,
        "SeatDeterminizer::sample -> SimWorld must allocate 0 times, observed {sample_allocs}"
    );
    assert_eq!(
        world.project_view(ViewerScope::Seat(Seat(0))),
        project_view(&truth, ViewerScope::Seat(Seat(0))),
        "SimWorld must preserve exact PlayerView equality for viewer"
    );
    assert!(world.verify_invariants().is_ok());

    // 2. All zero-alloc read accessors on SimWorld must allocate 0 times.
    let ((p0, p1, dist, in_range, alive_cnt), read_allocs) = measure_allocs(|| {
        let p0 = world.player(Seat(0));
        let p1 = world.player(Seat(1));
        let _h0 = world.hand(Seat(0)).len();
        let _eq0 = world.equip(Seat(0), EquipSlot::OffensiveHorse);
        let _j1 = world.judge_zone(Seat(1)).len();
        let _sp0 = world.special_pile_count(Seat(0), SpecialPileKind::Qianxun);
        let _pz = world.processing_zone().len();
        let _ex = world.is_exempt_from_hand_limit(Seat(0), slash);
        let _ar = world.attack_range(Seat(0));
        let _st = world.status();
        let _res = world.result();
        let _rnd = world.round();
        let _tc = world.turn_count();
        let _ats = world.active_turn_seat();
        let _ap = world.active_phase();
        let _dp = world.draw_pile_len();
        let _disc = world.discard_pile_len();
        (
            p0,
            p1,
            world.distance(Seat(0), Seat(1)),
            world.in_attack_range(Seat(0), Seat(1)),
            world.alive_count(),
        )
    });
    assert_eq!(
        read_allocs, 0,
        "SimWorld read-only accessors must allocate 0 times, observed {read_allocs}"
    );
    assert_eq!(p0.hp, 4);
    assert_eq!(p1.hp, 1);
    assert_eq!(dist, Some(1));
    assert!(in_range);
    assert_eq!(alive_cnt, 2);

    // 3. Drive lethal FireSlash through SimWorld -> Dying passes -> Death -> Finished;
    //    both final apply_action(Pass) and step_until_decision() -> Finished must allocate 0 times!
    world
        .apply_action(Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        })
        .unwrap();
    loop {
        match world.step_until_decision() {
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
                world.apply_action(Action::Pass).unwrap();
            }
            StepOutcome::Finished(_) => panic!("finished before final dying pass"),
        }
    }

    let (pass_res, pass_allocs) = measure_allocs(|| world.apply_action(Action::Pass));
    pass_res.unwrap();
    assert_eq!(
        pass_allocs, 0,
        "SimWorld::apply_action(Pass) under NoopSink must allocate 0 times, observed {pass_allocs}"
    );

    let (outcome, step_allocs) = measure_allocs(|| world.step_until_decision());
    assert_eq!(outcome, StepOutcome::Finished(MatchResult::LordLoyalistWin));
    assert_eq!(
        step_allocs, 0,
        "SimWorld::step_until_decision() -> Finished must allocate 0 times, observed {step_allocs}"
    );
    assert_eq!(world.status(), MatchStatus::Finished);
    assert_eq!(world.result(), Some(MatchResult::LordLoyalistWin));
    assert!(world.verify_invariants().is_ok());
}
