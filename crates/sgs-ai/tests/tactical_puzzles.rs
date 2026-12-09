mod tactical;

use tactical::harness::{
    RedLine, SuiteConfig, TacticalCategory, run_structural_self_check, run_suite,
};

#[test]
fn tactical_suite_structural_self_check() {
    let puzzles = tactical::all_puzzles();
    let summary = run_structural_self_check(&puzzles);

    assert_eq!(
        summary.category_count(TacticalCategory::LoyalistProtection),
        7,
        "Category 1 (Loyalist) must have exactly 7 puzzles"
    );
    assert_eq!(
        summary.category_count(TacticalCategory::RebelFocusFire),
        7,
        "Category 2 (Rebel) must have exactly 7 puzzles"
    );
    assert_eq!(
        summary.category_count(TacticalCategory::RenegadeControl),
        7,
        "Category 3 (Renegade) must have exactly 7 puzzles"
    );
    assert_eq!(
        summary.category_count(TacticalCategory::NullificationControl),
        6,
        "Category 4 (Nullification) must have exactly 6 puzzles"
    );
    assert_eq!(
        summary.category_count(TacticalCategory::MasochismChainRetrial),
        7,
        "Category 5 (Masochism/Chain/Retrial) must have exactly 7 puzzles"
    );
    assert_eq!(
        summary.category_count(TacticalCategory::SignatureCombos),
        6,
        "Category 6 (Signature Combos) must have exactly 6 puzzles"
    );
    assert_eq!(
        summary.red_lines_covered.len(),
        RedLine::ALL.len(),
        "full 40-puzzle suite must cover all 6 canonical zero-tolerance red lines"
    );
    for rl in RedLine::ALL {
        assert!(
            summary.red_lines_covered.contains(&rl),
            "missing canonical red line variant {rl:?}"
        );
    }
    assert_eq!(
        summary.red_line_puzzles, 7,
        "6 canonical red lines span 7 tagged puzzles (Red Line #2 covers both save-dying-lord and no-aoe-friendly-kill)"
    );
    for id in [
        "loy_01_save_dying_lord_red_line",
        "loy_02_no_aoe_friendly_kill_on_1hp_lord",
    ] {
        let p = puzzles
            .iter()
            .find(|p| p.id == id)
            .unwrap_or_else(|| panic!("missing Loyalist red-line puzzle {id}"));
        assert_eq!(
            p.red_line,
            Some(RedLine::LoyalistProtectLord),
            "both halves of Red Line #2 must be tagged RedLine::LoyalistProtectLord"
        );
        assert_eq!(p.eval_seeds().len(), 3);
    }
    assert_eq!(
        summary.total_puzzles, 40,
        "full tactical suite must contain exactly 40 puzzles (7+7+7+6+7+6)"
    );
}

#[test]
#[ignore = "heavy Standard(512) tactical suite; run with cargo test --release -p sgs-ai --test tactical_puzzles -- --ignored --nocapture"]
fn tactical_suite_standard_512() {
    let puzzles = tactical::all_puzzles();
    assert_eq!(puzzles.len(), 40, "expected full 40-puzzle suite");
    let report = run_suite(&puzzles, SuiteConfig::standard_512());
    println!("{report}");
    assert_eq!(
        report.distinct_red_lines_total(),
        6,
        "expected all 6 canonical red lines"
    );
    assert_eq!(
        report.red_lines_total(),
        7,
        "expected 7 red-line puzzles (21 red-line seed runs)"
    );
    assert_eq!(
        report.red_line_seed_runs(),
        (21, 21),
        "expected 21/21 red-line seed runs to pass"
    );
    report.assert_gates();
}
