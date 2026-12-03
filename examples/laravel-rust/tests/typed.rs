//! The fixtures of the active revision, through the `Bree` service this app
//! injects, using the generated bindings. Fixtures that expect a decision go
//! through the typed `decide`; fixtures that expect an error go through
//! `decide_value`, because their input does not fit the generated types (that
//! is the point of them).

use std::path::Path;

use app::shipment_eligibility::{Contract, Input};
use bree::policy::{Expectation, load_all};
use bree_laravel::{Bree, BreeConfig};

#[test]
fn the_active_revision_agrees_with_its_fixtures_through_the_typed_api() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../policies");
    let bree = Bree::open(&BreeConfig { policies: root.to_string_lossy().into_owned(), reload_interval_ms: 0 }).expect("policies load");
    let policies = load_all(&root).unwrap();
    let active = policies["shipment_eligibility"].active().clone();

    assert!(!active.fixtures.is_empty());
    for fixture in &active.fixtures {
        match &fixture.expect {
            Expectation::Output(expected) => {
                let input: Input = serde_json::from_value(fixture.input.clone())
                    .unwrap_or_else(|e| panic!("{}: the fixture input does not fit the generated Input: {e}", fixture.name));
                let decision = bree.decide::<Contract>(&input).unwrap_or_else(|e| panic!("{}: {e}", fixture.name));
                assert_eq!(&serde_json::to_value(&decision.output).unwrap(), expected, "{}", fixture.name);
                assert_eq!(decision.revision, active.id);
                assert_eq!(decision.contract_version, 1);
            }
            Expectation::Error(expected) => {
                let error = bree.decide_value::<Contract>(fixture.input.clone()).expect_err(&fixture.name);
                assert_eq!(&error.code, expected, "{}", fixture.name);
            }
        }
    }
}
