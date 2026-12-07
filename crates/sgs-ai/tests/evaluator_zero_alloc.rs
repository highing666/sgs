//! Mechanical guardrail: `StaticEvaluator::evaluate(&SimWorld)` and
//! `StaticEvaluator::evaluate_seat_strengths(&SimWorld)` must perform strictly
//! 0 heap allocations on the evaluation hot path (ticket #70, spec 03 §2).
//!
//! Runs in its own integration test binary so the counting `#[global_allocator]`
//! is isolated and deterministic.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use sgs_ai::{Evaluator, MindsetAdvisor, NoopMindsetAdvisor, StaticEvaluator};
use sgs_core::{
    CardKind, CardSpec, GameRng, GeneralId, HandNegEvidence, Phase, Role, ScenarioBuilder, Seat,
    SeatDeterminizer, SpecialPileKind,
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

#[test]
fn static_evaluator_performs_zero_heap_allocations_on_hot_path() {
    let runner = ScenarioBuilder::new(70_999)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Rebel)
        .seat_role(Seat(7), Role::Renegade)
        .seat_general(Seat(0), GeneralId(17)) // jie_sunquan
        .seat_general(Seat(1), GeneralId(2)) // jie_guojia
        .seat_general(Seat(2), GeneralId(1)) // jie_simayi
        .seat_general(Seat(3), GeneralId(10)) // jie_zhangfei
        .seat_general(Seat(4), GeneralId(22)) // jie_luxun
        .seat_general(Seat(5), GeneralId(16)) // pangtong
        .seat_general(Seat(6), GeneralId(24)) // lusu
        .seat_general(Seat(7), GeneralId(31)) // jiaxu
        .seat_hp(Seat(0), 3, 5)
        .seat_hp(Seat(1), 2, 3)
        .seat_hp(Seat(3), 4, 4)
        .seat_hp(Seat(7), 3, 3)
        .seat_chained(Seat(0))
        .seat_chained(Seat(1))
        .seat_turned_over(Seat(6))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Nullification),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::ExNihilo),
            ],
        )
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .seat_equip(Seat(3), CardSpec::kind(CardKind::ZhugeCrossbow))
        .seat_equip(Seat(5), CardSpec::kind(CardKind::Fan))
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_judge(Seat(3), CardSpec::kind(CardKind::Lightning), None)
        .seat_special_pile(
            Seat(4),
            SpecialPileKind::Qianxun,
            &[CardSpec::kind(CardKind::Slash)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let state = runner.state();
    let roles = core::array::from_fn(|i| state.players[i].role);
    let det = SeatDeterminizer::from_state(state, Seat(0));
    let mut rng = GameRng::from_u64_seed(999);
    let world = det.sample(roles, &HandNegEvidence::neutral(), &mut rng);

    let eval = StaticEvaluator::default();
    let advisor = NoopMindsetAdvisor;

    let (vals, eval_allocs) = measure_allocs(|| {
        let mut acc = eval.evaluate(&world);
        for _ in 0..64 {
            acc = advisor.adjust_values(&world, eval.evaluate(&world));
        }
        acc
    });
    assert_eq!(
        eval_allocs, 0,
        "StaticEvaluator::evaluate must allocate 0 bytes on heap, observed {eval_allocs}"
    );
    assert!(vals.lord_team.is_finite() && (0.0..=1.0).contains(&vals.lord_team));
    assert!(vals.rebel.is_finite() && (0.0..=1.0).contains(&vals.rebel));
    assert!(vals.renegade.is_finite() && (0.0..=1.0).contains(&vals.renegade));

    let (strengths, str_allocs) = measure_allocs(|| eval.evaluate_seat_strengths(&world));
    assert_eq!(
        str_allocs, 0,
        "StaticEvaluator::evaluate_seat_strengths must allocate 0 bytes on heap, observed {str_allocs}"
    );
    assert!(strengths.iter().all(|s| s.is_finite() && *s >= 0.0));
}
