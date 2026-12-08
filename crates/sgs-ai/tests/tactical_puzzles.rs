mod tactical;

use tactical::harness::{SuiteConfig, TacticalCategory, run_structural_self_check, run_suite};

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
        summary.red_line_count, 6,
        "full 40-puzzle suite must embed exactly 6 zero-tolerance red lines"
    );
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
        report.red_lines_total(),
        6,
        "expected exactly 6 red-line puzzles"
    );
    report.assert_gates();
}
