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
        summary.red_line_count, 4,
        "first 3 categories must embed exactly 4 zero-tolerance red lines"
    );
    assert_eq!(summary.total_puzzles, 21);
}

#[test]
#[ignore = "heavy Standard(512) tactical suite; run with cargo test --release -p sgs-ai --test tactical_puzzles -- --ignored --nocapture"]
fn tactical_suite_standard_512() {
    let puzzles = tactical::all_puzzles();
    let report = run_suite(&puzzles, SuiteConfig::standard_512());
    println!("{report}");
    report.assert_gates();
}
