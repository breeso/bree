use std::fs;
use std::path::Path;
use std::time::Duration;

use bree_core::{Bundle, Engine, ErrorCode, Limits, RuleSpec, check_dir};
use serde_json::json;

const FREE_SHIPPING: &str = r#"--!strict
-- Whether an order ships free.
export type Country = "CA" | "US"
export type Input = { order_total_cents: int, country: Country }
export type Output = { free: boolean }

local THRESHOLD_CENTS = { CA = 7500, US = 5000 }

return function(input: Input): Output
	if input.order_total_cents < 0 then
		invalid("order_total_cents", "must not be negative")
	end
	return { free = input.order_total_cents >= THRESHOLD_CENTS[input.country] }
end
"#;

const FREE_SHIPPING_TEST: &str = r#"--!strict
local free_shipping = require("./free_shipping")

test("US orders ship free from $50", function()
	expect(free_shipping({ order_total_cents = 5000, country = "US" }).free).toBe(true)
end)

test("CA orders under $75 pay for shipping", function()
	expect(free_shipping({ order_total_cents = 5000, country = "CA" })).toEqual({ free = false })
end)
"#;

fn write(dir: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

fn rules(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), files);
    dir
}

fn problems(dir: &Path) -> Vec<String> {
    let report = check_dir(dir, Limits::default());
    let mut out: Vec<String> = report.problems.iter().map(|p| p.to_string()).collect();
    for t in &report.tests {
        if let Some(f) = &t.failure {
            out.push(format!(
                "{}:{}: test \"{}\": {}",
                t.file,
                f.line.map(|l| l.to_string()).unwrap_or_default(),
                t.name,
                f.message
            ));
        }
    }
    out
}

#[test]
fn evaluates_with_a_digest_and_rejects_invalid_input() {
    let dir = rules(&[
        ("free_shipping.luau", FREE_SHIPPING),
        ("free_shipping.test.luau", FREE_SHIPPING_TEST),
    ]);
    let engine = Engine::open(dir.path()).unwrap();

    let d = engine
        .evaluate(
            "free_shipping",
            &json!({"order_total_cents": 8000, "country": "CA"}),
        )
        .unwrap();
    assert_eq!(d.output, json!({"free": true}));
    assert_eq!(d.rule, "free_shipping");
    assert!(
        d.digest.starts_with("sha256:") && d.digest.len() == 71,
        "{}",
        d.digest
    );

    let e = engine
        .evaluate(
            "free_shipping",
            &json!({"order_total_cents": -1, "country": "CA"}),
        )
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidInput);
    assert_eq!(e.violations[0].field, "order_total_cents");
    assert_eq!(e.violations[0].message, "must not be negative");

    let e = engine
        .evaluate(
            "free_shipping",
            &json!({"order_total_cents": 1.5, "country": "MX", "coupon": "X"}),
        )
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidInput);
    let shown: Vec<String> = e.violations.iter().map(|v| v.to_string()).collect();
    assert_eq!(
        shown,
        [
            "order_total_cents: must be a whole number",
            "country: must be one of \"CA\", \"US\"",
            "coupon: is not a field of this type"
        ]
    );

    let e = engine.evaluate("nope", &json!({})).unwrap_err();
    assert_eq!(e.code, ErrorCode::RuleNotFound);
}

#[test]
fn type_errors_name_the_file_and_line() {
    let broken = FREE_SHIPPING.replace(
        "input.order_total_cents >= THRESHOLD",
        "input.order_totl_cents >= THRESHOLD",
    );
    let dir = rules(&[("free_shipping.luau", &broken)]);
    assert_eq!(
        problems(dir.path()),
        ["free_shipping.luau:13: Key 'order_totl_cents' not found in table 'Input'"]
    );
}

#[test]
fn a_test_that_expects_an_impossible_value_is_a_type_error() {
    let test =
        FREE_SHIPPING_TEST.replace("toEqual({ free = false })", "toEqual({ free = \"no\" })");
    let dir = rules(&[
        ("free_shipping.luau", FREE_SHIPPING),
        ("free_shipping.test.luau", &test),
    ]);
    let found = problems(dir.path());
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("free_shipping.test.luau:9: "),
        "{found:?}"
    );
}

#[test]
fn a_failing_test_names_its_line_and_both_values() {
    let wrong = FREE_SHIPPING.replace(">= THRESHOLD", "> THRESHOLD");
    let dir = rules(&[
        ("free_shipping.luau", &wrong),
        ("free_shipping.test.luau", FREE_SHIPPING_TEST),
    ]);
    assert_eq!(
        problems(dir.path()),
        [
            "free_shipping.test.luau:5: test \"US orders ship free from $50\": expected true, got false"
        ]
    );
}

#[test]
fn a_rule_that_returns_the_wrong_thing_is_caught() {
    let not_a_function =
        "export type Input = { a: int }\nexport type Output = { b: int }\nreturn 5\n";
    let dir = rules(&[("r.luau", not_a_function)]);
    let found = problems(dir.path());
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("r.luau: must return a function that takes Input and returns Output"),
        "{found:?}"
    );

    let half = "export type Input = { a: int }\nreturn function(input: Input) return input end\n";
    let dir = rules(&[("half.luau", half)]);
    assert_eq!(
        problems(dir.path()),
        ["half.luau: exports Input but not Output; a rule exports both, a module neither"]
    );

    let untyped = "export type Input = { a: int, f: (number) -> number }\nexport type Output = { ok: boolean }\nreturn function(input: Input): Output return { ok = true } end\n";
    let dir = rules(&[("untyped.luau", untyped)]);
    let found = problems(dir.path());
    assert!(
        found[0].starts_with("untyped.luau:1: function types cannot be passed in or out of a rule"),
        "{found:?}"
    );
}

#[test]
fn errors_and_runaway_rules_fail_tests_with_their_cause() {
    let rule = r#"--!strict
export type Input = { mode: "spin" | "allocate" | "crash" }
export type Output = { done: boolean }
return function(input: Input): Output
	if input.mode == "spin" then
		local n = 0
		while n >= 0 do
			n += 1
		end
	elseif input.mode == "allocate" then
		local grown: { string } = {}
		local i = 0
		while i >= 0 do
			i += 1
			grown[i] = string.rep("x", 1024) .. tostring(i)
		end
	else
		local missing: { [string]: { name: string } } = {}
		return { done = missing["x"].name == "y" }
	end
	return { done = true }
end
"#;
    let test = r#"--!strict
local runaway = require("./runaway")
test("spin", function()
	runaway({ mode = "spin" })
end)
test("allocate", function()
	runaway({ mode = "allocate" })
end)
test("crash", function()
	runaway({ mode = "crash" })
end)
"#;
    let dir = rules(&[("runaway.luau", rule), ("runaway.test.luau", test)]);
    let found = problems(dir.path());
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(
        found[0].contains(
            "test \"spin\": execution_limit_exceeded: the rule ran past its limit of 1000000 steps"
        ),
        "{found:?}"
    );
    assert!(
        found[1].contains("test \"allocate\": memory_limit_exceeded"),
        "{found:?}"
    );
    assert!(
        found[2].contains("test \"crash\": rule_error: runaway.luau:19: attempt to index nil"),
        "{found:?}"
    );

    let engine = Engine::builder()
        .dir(dir.path())
        .limits(Limits {
            max_steps: 10_000,
            ..Limits::default()
        })
        .build()
        .unwrap_err()
        .to_string();
    assert!(engine.contains("10000 steps"), "{engine}");
}

#[test]
fn modules_and_folders() {
    let money = "--!strict\nexport type Cents = int\nexport type Currency = \"CAD\" | \"USD\"\nexport type Money = { cents: Cents, currency: Currency }\nlocal M = {}\nfunction M.dollars(m: Money): number return m.cents / 100 end\nreturn M\n";
    let refund = r#"--!strict
local Money = require("../shared/money")
export type Input = { paid: Money.Money, days_since_purchase: int }
export type Output = { refund: Money.Money }
return function(input: Input): Output
	if input.days_since_purchase > 30 then
		return { refund = { cents = 0, currency = input.paid.currency } }
	end
	return { refund = input.paid }
end
"#;
    let dir = rules(&[
        ("shared/money.luau", money),
        ("billing/refunds.luau", refund),
    ]);
    let engine = Engine::open(dir.path()).unwrap();
    let names: Vec<String> = engine.rules().into_iter().map(|r| r.name).collect();
    assert_eq!(names, ["billing/refunds"]);
    let d = engine
        .evaluate(
            "billing/refunds",
            &json!({"paid": {"cents": 1250, "currency": "CAD"}, "days_since_purchase": 3}),
        )
        .unwrap();
    assert_eq!(
        d.output,
        json!({"refund": {"cents": 1250, "currency": "CAD"}})
    );
    let types = &engine.rule("billing/refunds").unwrap().types;
    assert_eq!(types.order, ["Input", "Money", "Currency", "Output"]);
}

#[test]
fn reloads_keep_the_last_good_rules_and_refuse_changed_types() {
    let dir = rules(&[
        ("free_shipping.luau", FREE_SHIPPING),
        ("free_shipping.test.luau", FREE_SHIPPING_TEST),
    ]);
    let fingerprint = Engine::open(dir.path()).unwrap().rules()[0]
        .fingerprint
        .clone();
    let bundle: &'static Bundle = Box::leak(Box::new(Bundle {
        root: "rules",
        sources: &[],
        rules: Box::leak(
            vec![RuleSpec {
                name: "free_shipping",
                fingerprint: Box::leak(fingerprint.into_boxed_str()),
            }]
            .into_boxed_slice(),
        ),
    }));
    let engine = Engine::builder()
        .bundle(bundle)
        .dir(dir.path())
        .reload_every(Duration::from_millis(20))
        .build()
        .unwrap();
    let input = json!({"order_total_cents": 6000, "country": "CA"});
    assert_eq!(
        engine.evaluate("free_shipping", &input).unwrap().output,
        json!({"free": false})
    );

    // Same types, new threshold: picked up by the background thread.
    write(
        dir.path(),
        &[(
            "free_shipping.luau",
            &FREE_SHIPPING.replace("CA = 7500", "CA = 6000"),
        )],
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while engine.evaluate("free_shipping", &input).unwrap().output != json!({"free": true}) {
        assert!(
            std::time::Instant::now() < deadline,
            "the change was not picked up: {:?}",
            engine.last_reload_error()
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // A change that fails its tests is refused.
    write(
        dir.path(),
        &[(
            "free_shipping.luau",
            &FREE_SHIPPING.replace("US = 5000", "US = 9000"),
        )],
    );
    let error = engine.reload().unwrap_err().to_string();
    assert!(
        error.contains("test \"US orders ship free from $50\" failed\n"),
        "{error}"
    );
    assert_eq!(
        engine.evaluate("free_shipping", &input).unwrap().output,
        json!({"free": true})
    );

    // A change to the types is refused: the application was built with the old ones.
    let retyped =
        FREE_SHIPPING.replace("country: Country }", "country: Country, coupon: string? }");
    write(dir.path(), &[("free_shipping.luau", &retyped)]);
    let error = engine.reload().unwrap_err().to_string();
    assert!(
        error.contains("changed its Input or Output types since this application was built"),
        "{error}"
    );
    assert!(engine.last_reload_error().is_some());
    assert_eq!(
        engine.evaluate("free_shipping", &input).unwrap().output,
        json!({"free": true})
    );
}

#[test]
fn the_reload_hook_reports_what_changed_and_what_was_refused() {
    use std::sync::{Arc, Mutex};

    let dir = rules(&[
        ("free_shipping.luau", FREE_SHIPPING),
        ("free_shipping.test.luau", FREE_SHIPPING_TEST),
    ]);
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    let engine = Engine::builder()
        .dir(dir.path())
        .on_reload(move |event| {
            let line = match event {
                bree_core::ReloadEvent::Loaded { changed, removed } => {
                    let names: Vec<&str> = changed.iter().map(|r| r.name.as_str()).collect();
                    format!("loaded {names:?} removed {removed:?}")
                }
                bree_core::ReloadEvent::Refused(error) => format!("refused {}", error.0.len()),
            };
            log.lock().unwrap().push(line);
        })
        .build()
        .unwrap();

    assert!(!engine.reload().unwrap(), "nothing changed yet");
    write(
        dir.path(),
        &[(
            "free_shipping.luau",
            &FREE_SHIPPING.replace("CA = 7500", "CA = 6000"),
        )],
    );
    assert!(engine.reload().unwrap());
    write(
        dir.path(),
        &[(
            "free_shipping.luau",
            &FREE_SHIPPING.replace("US = 5000", "US = 9000"),
        )],
    );
    assert!(engine.reload().is_err());
    assert_eq!(
        *seen.lock().unwrap(),
        ["loaded [\"free_shipping\"] removed []", "refused 1"]
    );
}

#[test]
fn integer_is_spelled_int() {
    let rule = FREE_SHIPPING.replace("order_total_cents: int,", "order_total_cents: integer,");
    let dir = rules(&[("free_shipping.luau", &rule)]);
    let found = problems(dir.path());
    assert!(
        found
            .iter()
            .any(|p| p.ends_with("Unknown type 'integer'; Bree's whole-number type is int")),
        "{found:?}"
    );
}

#[test]
fn a_cyclic_or_very_deep_output_is_an_error_not_a_crash() {
    let rule = r#"--!strict
export type Node = { next: Node? }
export type Input = { mode: "cycle" | "deep" }
export type Output = { head: Node }

return function(input: Input): Output
	local head: Node = {}
	if input.mode == "cycle" then
		head.next = head
	else
		local node = head
		for _ = 1, 5000 do
			local next: Node = {}
			node.next = next
			node = next
		end
	end
	return { head = head }
end
"#;
    let dir = rules(&[("linked.luau", rule)]);
    let engine = Engine::open(dir.path()).unwrap();
    for mode in ["cycle", "deep"] {
        let e = engine
            .evaluate("linked", &json!({ "mode": mode }))
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidOutput, "{mode}: {e:?}");
        assert!(
            e.violations[0].message.contains("nested more than"),
            "{mode}: {:?}",
            e.violations
        );
    }
}

#[cfg(unix)]
#[test]
fn a_symlink_back_up_the_tree_is_read_once() {
    let dir = rules(&[
        ("free_shipping.luau", FREE_SHIPPING),
        ("free_shipping.test.luau", FREE_SHIPPING_TEST),
    ]);
    std::os::unix::fs::symlink(dir.path(), dir.path().join("loop")).unwrap();
    let engine = Engine::builder()
        .dir(dir.path())
        .reload_every(Duration::from_millis(10))
        .build()
        .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let rules: Vec<_> = engine.rules().iter().map(|r| r.name.clone()).collect();
    assert_eq!(rules, ["free_shipping"]);
}
