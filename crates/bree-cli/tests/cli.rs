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
    let keys: Vec<&String> = decision.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["rule", "digest", "fingerprint", "output"]);
    let report: serde_json::Value =
        serde_json::from_slice(&bree(&example_rules(), &["check", "--json"], None).stdout).unwrap();
    assert_eq!(decision["fingerprint"], report["rules"][0]["fingerprint"]);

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

/// A copy of `bree init`'s rules, and a manifest for them.
fn init_with_manifest() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let rules = dir.path().join("rules");
    assert!(bree(&rules, &["init"], None).status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&bree(&rules, &["check", "--json"], None).stdout).unwrap();
    let manifest = dir.path().join("app.json");
    std::fs::write(
        &manifest,
        serde_json::json!({
            "bree": "0.1.0",
            "rules": [{ "name": "free_shipping", "fingerprint": report["rules"][0]["fingerprint"] }],
        })
        .to_string(),
    )
    .unwrap();
    (dir, rules, manifest)
}

#[test]
fn check_expect_passes_a_logic_only_change() {
    let (_dir, rules, manifest) = init_with_manifest();
    let path = rules.join("free_shipping.luau");
    let source = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, source.replace("CA = 7500", "CA = 8000")).unwrap();
    // A rule the application does not know yet is reported, not refused.
    std::fs::write(
        rules.join("gift_wrap.luau"),
        "export type Input = { item: string }\nexport type Output = { wrap: boolean }\nreturn function(input: Input): Output return { wrap = true } end\n",
    )
    .unwrap();

    let out = bree(
        &rules,
        &["check", "--expect", manifest.to_str().unwrap()],
        None,
    );
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{stdout}{}", text(&out.stderr));
    assert!(
        stdout.contains("new  gift_wrap: the application was not built with it, so it can only evaluate it by name\n"),
        "{stdout}"
    );
    assert!(
        stdout
            .ends_with("every rule the application was built with is here, with the same types\n"),
        "{stdout}"
    );
}

#[test]
fn check_expect_fails_on_changed_types_or_a_missing_rule() {
    let (_dir, rules, manifest) = init_with_manifest();
    let path = rules.join("free_shipping.luau");
    let source = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        source.replace(
            "\tcountry: Country,",
            "\tcountry: Country,\n\tcoupon: string?,",
        ),
    )
    .unwrap();
    let mut expected: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();
    expected["rules"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({ "name": "billing/refunds", "fingerprint": "0000000000000000" }));
    std::fs::write(&manifest, expected.to_string()).unwrap();
    let manifest = manifest.to_str().unwrap();

    let out = bree(&rules, &["check", "--expect", manifest], None);
    let stdout = text(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stdout}");
    // The rules themselves pass; only the comparison fails.
    assert!(stdout.contains("1 rule, 3 tests passed\n"), "{stdout}");
    assert!(
        stdout.contains(
            "free_shipping.luau: changed its Input or Output types since this application was built"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains("billing/refunds.luau: is missing, but this application was built with it"),
        "{stdout}"
    );
    assert!(
        stdout.contains("FAIL ")
            && stdout.contains("the application would refuse these rules (2 problems)"),
        "{stdout}"
    );

    let out = bree(&rules, &["check", "--json", "--expect", manifest], None);
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["ok"], false);
    assert_eq!(report["expect"]["ok"], false);
    assert_eq!(report["expect"]["problems"].as_array().unwrap().len(), 2);
    assert_eq!(report["tests"].as_array().unwrap().len(), 3);

    // A file that is not a manifest is an error, not a pass.
    std::fs::write(rules.join("../bad.json"), "{}").unwrap();
    let out = bree(
        &rules,
        &[
            "check",
            "--expect",
            rules.join("../bad.json").to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stderr).contains("not a Bree manifest"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn limit_flags_reach_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("spin.luau"),
        "export type Input = { n: int }\nexport type Output = { n: int }\nreturn function(input: Input): Output\n\tlocal total = 0\n\tfor i = 1, input.n do total += i end\n\treturn { n = total }\nend\n",
    )
    .unwrap();

    let out = bree(dir.path(), &["run", "spin"], Some(r#"{"n": 1000}"#));
    assert!(out.status.success(), "{}", text(&out.stdout));

    let out = bree(
        dir.path(),
        &["run", "spin", "--max-steps", "100"],
        Some(r#"{"n": 1000}"#),
    );
    assert_eq!(out.status.code(), Some(2));
    let error: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(error["error"]["code"], "execution_limit_exceeded");
    assert_eq!(
        error["error"]["message"],
        "the rule ran past its limit of 100 steps"
    );

    let out = bree(
        dir.path(),
        &[
            "run",
            "spin",
            "--max-steps",
            "100000000000",
            "--timeout-ms",
            "50",
        ],
        Some(r#"{"n": 1000000000}"#),
    );
    let error: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        error["error"]["message"],
        "the rule ran past its time limit of 50 ms"
    );

    std::fs::write(
        dir.path().join("big.luau"),
        "export type Input = { n: int }\nexport type Output = { n: int }\nreturn function(input: Input): Output\n\treturn { n = #string.rep(\"x\", input.n) }\nend\n",
    )
    .unwrap();
    let out = bree(
        dir.path(),
        &["run", "big", "--max-memory-bytes", "1000000"],
        Some(r#"{"n": 2000000}"#),
    );
    let error: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(error["error"]["code"], "memory_limit_exceeded");

    // Tests run under the same limits, so check takes them too.
    std::fs::write(
        dir.path().join("spin.test.luau"),
        "local spin = require(\"./spin\")\ntest(\"adds up\", function()\n\texpect(spin({ n = 1000 }).n).toBe(500500)\nend)\n",
    )
    .unwrap();
    assert!(bree(dir.path(), &["check"], None).status.success());
    let out = bree(dir.path(), &["check", "--max-steps", "100"], None);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stdout).contains("the rule ran past its limit of 100 steps"),
        "{}",
        text(&out.stdout)
    );

    // serve takes them, and its own concurrency flags.
    let help = text(&bree(dir.path(), &["serve", "--help"], None).stdout);
    for flag in [
        "--max-steps",
        "--max-memory-bytes",
        "--timeout-ms",
        "--max-concurrent",
        "--max-wait-ms",
    ] {
        assert!(help.contains(flag), "{flag} missing from:\n{help}");
    }
    let out = bree(dir.path(), &["serve", "--max-concurrent", "0"], None);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
}
