//! Every fixture of every revision in `policies/`, evaluated by the `bree run`
//! binary: input on standard input, the decision or error as JSON on standard
//! output, exit status 0 for a decision and 2 for an error.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use bree::policy::{Expectation, load_all};
use serde_json::Value;

#[test]
fn every_fixture_passes_through_bree_run() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../policies");
    let policies = load_all(&root).expect("the policies load");

    let mut ran = 0;
    let mut failures = Vec::new();
    for policy in policies.values() {
        for revision in policy.revisions.values() {
            for fixture in &revision.fixtures {
                let label = format!("{}@{} {}", policy.name, revision.id, fixture.name);
                let mut child = Command::new(env!("CARGO_BIN_EXE_bree"))
                    .arg("--policies")
                    .arg(&root)
                    .args(["run", &policy.name, "--revision", &revision.id])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .expect("bree runs");
                child.stdin.take().unwrap().write_all(fixture.input.to_string().as_bytes()).unwrap();
                let out = child.wait_with_output().unwrap();
                let printed: Value = match serde_json::from_slice(&out.stdout) {
                    Ok(v) => v,
                    Err(e) => {
                        failures.push(format!("{label}: stdout is not JSON ({e}): {}", String::from_utf8_lossy(&out.stdout)));
                        continue;
                    }
                };
                match &fixture.expect {
                    Expectation::Output(expected) => {
                        if out.status.code() != Some(0) || &printed["output"] != expected || printed["revision"] != revision.id.as_str() {
                            failures.push(format!("{label}: expected {expected} from {}, got {printed} (exit {:?})", revision.id, out.status.code()));
                        }
                    }
                    Expectation::Error(expected) => {
                        if out.status.code() != Some(2) || printed["error"]["code"] != expected.as_str() {
                            failures.push(format!("{label}: expected {} with exit 2, got {printed} (exit {:?})", expected.as_str(), out.status.code()));
                        }
                    }
                }
                ran += 1;
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(ran >= 16, "expected at least 16 fixtures, ran {ran}");
}
