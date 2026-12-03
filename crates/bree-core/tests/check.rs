use std::path::Path;

use bree_core::{Limits, check_dir};

#[test]
fn the_example_rules_type_check_and_pass_their_tests() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/laravel-rust/rules");
    let report = check_dir(&root, Limits::default());
    for p in &report.problems {
        eprintln!("problem: {p}");
    }
    for t in &report.tests {
        eprintln!(
            "{} {} :: {:?}",
            if t.passed() { "ok  " } else { "FAIL" },
            t.name,
            t.failure
        );
    }
    assert!(report.ok());
    assert_eq!(report.tests.len(), 8);
}
