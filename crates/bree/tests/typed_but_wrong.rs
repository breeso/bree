//! `examples/typed-but-wrong` changes one comparison (`>` to `>=`). The Luau
//! checker accepts it, because comparing two integers is well typed. Only the
//! `at_weight_limit` fixture catches that a parcel at exactly the limit is
//! now refused.

use std::path::Path;

use bree::check::{CheckOptions, Severity, Stage, check};

#[test]
fn the_types_pass_and_a_fixture_fails() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/typed-but-wrong/policies");
    // CI sets BREE_LUAU_ANALYZE. Without it, skip only the type check, and
    // still prove the fixture catches the bug.
    let typecheck = std::env::var_os("BREE_LUAU_ANALYZE").is_some();
    let report = check(&root, &CheckOptions { skip_typecheck: !typecheck, ..CheckOptions::default() });

    let errors: Vec<_> = report.findings.iter().filter(|f| f.severity == Severity::Error).collect();
    assert_eq!(errors.len(), 1, "{:#?}", report.findings);
    assert_eq!(errors[0].stage, Stage::Fixture);
    assert!(errors[0].message.contains("at_weight_limit"));
    assert_eq!(report.fixtures_failed, 1);
    if typecheck {
        assert!(report.typecheck.is_some(), "luau-analyze should have run");
    }
}
