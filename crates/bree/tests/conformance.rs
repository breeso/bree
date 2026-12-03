//! Every fixture of every revision in `policies/`, evaluated through the Rust
//! API (`Engine::evaluate_request`), the same entry point Laravel Rust and the
//! HTTP server use. `bree check` runs the same fixtures; this proves the
//! public API agrees with it.

use std::path::Path;

use bree::policy::{Expectation, load_all};
use bree::{Engine, Request};

#[test]
fn every_fixture_passes_through_the_rust_api() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../policies");
    let policies = load_all(&root).expect("the policies load");
    let engine = Engine::open(&root).expect("the engine opens");

    let mut ran = 0;
    let mut failures = Vec::new();
    for policy in policies.values() {
        for revision in policy.revisions.values() {
            for fixture in &revision.fixtures {
                let request = Request {
                    policy: policy.name.clone(),
                    input: fixture.input.clone(),
                    revision: Some(revision.id.clone()),
                    contract_version: Some(revision.contract_version),
                };
                let label = format!("{}@{} {}", policy.name, revision.id, fixture.name);
                match (&fixture.expect, engine.evaluate_request(&request)) {
                    (Expectation::Output(expected), Ok(evaluation)) => {
                        if &evaluation.output != expected {
                            failures.push(format!("{label}: expected {expected}, got {}", evaluation.output));
                        }
                        if evaluation.revision != revision.id || evaluation.revision_digest != revision.digest {
                            failures.push(format!("{label}: the decision names the wrong revision"));
                        }
                    }
                    (Expectation::Error(expected), Err(error)) => {
                        if &error.code != expected {
                            failures.push(format!("{label}: expected {}, got {}", expected.as_str(), error.code.as_str()));
                        }
                    }
                    (Expectation::Output(_), Err(error)) => failures.push(format!("{label}: expected a decision, got {error}")),
                    (Expectation::Error(expected), Ok(evaluation)) => {
                        failures.push(format!("{label}: expected {}, got {}", expected.as_str(), evaluation.output))
                    }
                }
                ran += 1;
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(ran >= 16, "expected at least 16 fixtures, ran {ran}");
}
