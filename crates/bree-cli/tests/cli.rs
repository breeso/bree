use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn bree(rules: &Path, args: &[&str], stdin: Option<&str>) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bree"))
        .arg("--rules")
        .arg(rules)
        .args(args)
        .env_remove("BREE_RULES")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    if let Some(text) = stdin {
        input.write_all(text.as_bytes()).unwrap();
    }
    drop(input);
    child.wait_with_output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

fn example_rules() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/laravel-rust/rules")
}

#[test]
fn check_passes_on_the_example_rules() {
    let out = bree(&example_rules(), &["check"], None);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{stdout}{}", text(&out.stderr));
    assert!(
        stdout.contains("ok   shipment_eligibility  8 tests passed"),
        "{stdout}"
    );
    assert!(stdout.ends_with("1 rule, 8 tests passed\n"), "{stdout}");
}

#[test]
fn check_fails_and_names_the_test() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "shipment_eligibility.luau",
        "shipment_eligibility.test.luau",
    ] {
        let source = std::fs::read_to_string(example_rules().join(name)).unwrap();
        let source = source.replace(
            "input.weight_grams > limit.max_weight_grams",
            "input.weight_grams >= limit.max_weight_grams",
        );
        std::fs::write(dir.path().join(name), source).unwrap();
    }
    let out = bree(dir.path(), &["check"], None);
    let stdout = text(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stdout}");
    assert!(
        stdout.contains("shipment_eligibility.test.luau:29: test \"a parcel exactly at the weight limit ships\" failed\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains("FAIL shipment_eligibility  1 of 8 tests failed"),
        "{stdout}"
    );

    let out = bree(dir.path(), &["check", "--json"], None);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["ok"], false);
    let failed: Vec<&serde_json::Value> = report["tests"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["passed"] == false)
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["failure"]["line"], 29);
}

#[test]
fn run_prints_a_decision_or_an_error() {
    let input = r#"{"origin_postal_prefix":"M5V","destination_postal_prefix":"H2X","weight_grams":1200,"service":"standard",
        "service_limits":[{"service":"standard","max_weight_grams":30000,"origin_prefixes":["M"],"destination_prefixes":["H"]}]}"#;
    let out = bree(
        &example_rules(),
        &["run", "shipment_eligibility"],
        Some(input),
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    let decision: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        decision["output"],
        serde_json::json!({ "eligible": true, "reason": "eligible" })
    );

    let out = bree(
        &example_rules(),
        &["run", "shipment_eligibility"],
        Some(&input.replace("1200", "0")),
    );
    assert_eq!(out.status.code(), Some(2));
    let error: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(error["error"]["code"], "invalid_input");

    let out = bree(&example_rules(), &["run", "nope"], Some("{}"));
    assert_eq!(out.status.code(), Some(2));

    let out = bree(Path::new("does-not-exist"), &["run", "nope"], Some("{}"));
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stderr).starts_with("error: "),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn init_writes_a_rule_that_passes_check() {
    let dir = tempfile::tempdir().unwrap();
    let rules = dir.path().join("rules");
    let out = bree(&rules, &["init"], None);
    assert!(out.status.success(), "{}", text(&out.stderr));
    for name in [
        "bree.d.luau",
        "free_shipping.luau",
        "free_shipping.test.luau",
    ] {
        assert!(rules.join(name).exists(), "{name} was not written");
    }

    let out = bree(&rules, &["check"], None);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.ends_with("1 rule, 3 tests passed\n"), "{stdout}");

    // Running init again keeps the rules and refreshes the definitions.
    std::fs::write(
        rules.join("free_shipping.luau"),
        std::fs::read_to_string(rules.join("free_shipping.luau")).unwrap() + "\n",
    )
    .unwrap();
    let out = bree(&rules, &["init"], None);
    let stdout = text(&out.stdout);
    assert!(stdout.contains("updated "), "{stdout}");
    assert!(!stdout.contains("free_shipping"), "{stdout}");
}
