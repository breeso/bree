//! Rules that try to leave the sandbox or run past its limits. Each one
//! must fail its own evaluation, with the right error, and nothing else.

use std::time::{Duration, Instant};

use bree_core::{Engine, ErrorCode, EvalError, Limits};
use serde_json::{Value, json};

/// A rule whose body is `body`. `local x: any = ...` gets past the type
/// checker, so these exercise the runtime, not the checker.
fn rule(body: &str) -> String {
    format!(
        "--!strict\nexport type Input = {{ n: int }}\nexport type Output = {{ ok: boolean }}\n\nreturn function(input: Input): Output\n{body}\nend\n"
    )
}

const LIMITS: Limits = Limits {
    max_steps: 1_000_000,
    max_memory_bytes: 16 * 1024 * 1024,
    timeout: Duration::from_secs(5),
};

fn engine_with(files: &[(&str, &str)], limits: Limits) -> (tempfile::TempDir, Engine) {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let engine = Engine::builder()
        .dir(dir.path())
        .limits(limits)
        .build()
        .unwrap();
    (dir, engine)
}

fn run_with(body: &str, limits: Limits) -> Result<Value, EvalError> {
    let (_dir, engine) = engine_with(&[("r.luau", &rule(body))], limits);
    engine.evaluate("r", &json!({ "n": 1 })).map(|d| d.output)
}

fn run(body: &str) -> Result<Value, EvalError> {
    run_with(body, LIMITS)
}

fn fails(body: &str, code: ErrorCode) -> String {
    match run(body) {
        Ok(out) => panic!("{body}\nreturned {out}, expected {code}"),
        Err(e) => {
            assert_eq!(
                e.code, code,
                "{body}\nfailed with {}: {}",
                e.code, e.message
            );
            e.message
        }
    }
}

/// The global is not there at run time. Read through `_G`, since the type
/// checker already refuses a rule that names an unknown global.
fn absent(path: &str) {
    let mut lookup = String::from("local x: any = _G");
    for part in path.split('.') {
        lookup.push_str(&format!("\nif x ~= nil then x = x[\"{part}\"] end"));
    }
    let out = run(&format!("{lookup}\nreturn {{ ok = x == nil }}")).unwrap();
    assert_eq!(out, json!({ "ok": true }), "{path} is reachable");
}

#[test]
fn no_files_process_clock_or_reflection() {
    for global in [
        "os",
        "io",
        "debug",
        "getfenv",
        "setfenv",
        "loadstring",
        "load",
        "dofile",
        "loadfile",
        "newproxy",
        "print",
        "collectgarbage",
        "gcinfo",
        "coroutine",
        "package",
        "math.random",
        "math.randomseed",
        "string.dump",
    ] {
        absent(global);
    }
    // The type checker refuses them by name, so a rule that uses one fails
    // its check instead of its first call.
    for (body, global) in [
        ("local t = os.time()", "os"),
        ("local t = os.clock()", "os"),
        ("print(\"x\")", "print"),
        ("local f = loadstring(\"return 1\")", "loadstring"),
        ("local e = getfenv(1)", "getfenv"),
        ("debug.traceback()", "debug"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("r.luau"),
            rule(&format!("{body}\nreturn {{ ok = true }}")),
        )
        .unwrap();
        let problem = Engine::open(dir.path()).unwrap_err().to_string();
        assert!(
            problem.contains(&format!("Unknown global '{global}'")),
            "{body}: {problem}"
        );
    }
}

#[test]
fn shared_tables_are_read_only() {
    for body in [
        // Replacing a string method for every string.
        "local mt: any = getmetatable(\"\")\nmt.__index.upper = function() return \"x\" end",
        "local mt: any = getmetatable(\"\")\nmt.__index = {}",
        "local s: any = string\nrawset(s, \"x\", 1)",
        "local s: any = string\nsetmetatable(s, {})",
        "local m: any = math\nm.floor = function() return 0 end",
        "local g: any = _G\ng.invalid = nil",
        "local g: any = _G\nrawset(g, \"leak\", 1)",
    ] {
        let message = fails(
            &format!("{body}\nreturn {{ ok = true }}"),
            ErrorCode::RuleError,
        );
        assert!(message.contains("readonly"), "{body}: {message}");
    }
}

#[test]
fn require_stays_inside_the_rules_directory() {
    for (spec, message) in [
        ("../../etc/passwd", "leaves the rules directory"),
        ("../outside", "leaves the rules directory"),
        ("/etc/passwd", "paths must start with ./ or ../"),
        ("C:/Windows/win", "paths must start with ./ or ../"),
        ("shared", "paths must start with ./ or ../"),
        ("./missing", "no module missing.luau in the rules directory"),
    ] {
        let got = fails(
            &format!("local r: any = require\nr(\"{spec}\")\nreturn {{ ok = true }}"),
            ErrorCode::RuleError,
        );
        assert!(got.contains(message), "require({spec}): {got}");
    }

    // A file beside the rules directory exists, but cannot be required.
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("secret.luau"), "return { key = \"x\" }").unwrap();
    let rules = root.path().join("rules");
    std::fs::create_dir(&rules).unwrap();
    std::fs::write(
        rules.join("r.luau"),
        rule("local r: any = require\nr(\"../secret\")\nreturn { ok = true }"),
    )
    .unwrap();
    let engine = Engine::builder().dir(&rules).build().unwrap();
    let e = engine.evaluate("r", &json!({ "n": 1 })).unwrap_err();
    assert!(e.message.contains("leaves the rules directory"), "{e}");
}

#[test]
fn endless_loops_stop_at_the_step_limit() {
    for body in [
        "while true do end",
        "local function f(): () f() end\nlocal g: any = f\nwhile true do pcall(g) end",
        "local n = 0\nrepeat n += 1 until n < 0",
        // Inside a callback the standard library calls.
        "local t = {}\nfor i = 1, 100 do t[i] = i end\ntable.sort(t, function(a: number, b: number): boolean while true do end end)",
        "local s = string.gsub(\"aaaa\", \"a\", function(): string while true do end end)",
        // A pattern that backtracks for a very long time.
        "local s = string.rep(\"a\", 3000)\nlocal _ = string.find(s, \".-.-.-.-.-.-.-b\")",
    ] {
        let message = fails(
            &format!("{body}\nreturn {{ ok = true }}"),
            ErrorCode::ExecutionLimitExceeded,
        );
        assert_eq!(message, "the rule ran past its limit of 1000000 steps");
    }
}

#[test]
fn the_time_limit_stops_what_the_step_limit_does_not() {
    let limits = Limits {
        max_steps: u64::MAX,
        timeout: Duration::from_millis(200),
        ..LIMITS
    };
    let started = Instant::now();
    let e = run_with(
        "local s = string.rep(\"a\", 200000)\nlocal _ = string.find(s, \".-.-.-.-.-.-.-b\")\nreturn { ok = true }",
        limits,
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::ExecutionLimitExceeded);
    assert_eq!(e.message, "the rule ran past its time limit of 200 ms");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_limit_caught_with_pcall_still_fails_the_call() {
    // The rule catches the limit error and returns as if nothing happened.
    let message = fails(
        "pcall(function() while true do end end)\nreturn { ok = true }",
        ErrorCode::ExecutionLimitExceeded,
    );
    assert_eq!(message, "the rule ran past its limit of 1000000 steps");

    let limits = Limits {
        max_steps: u64::MAX,
        timeout: Duration::from_millis(100),
        ..LIMITS
    };
    let e = run_with(
        "pcall(function() while true do end end)\nreturn { ok = true }",
        limits,
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::ExecutionLimitExceeded);
}

#[test]
fn memory_bombs_stop_at_the_memory_limit() {
    for body in [
        "local s = string.rep(\"x\", 1e9)",
        "local s = \"x\"\nfor i = 1, 40 do s ..= s end",
        "local t = {}\nfor i = 1, 1e8 do t[i] = i end",
        "local b = buffer.create(1e9)",
        "local t = {}\nfor i = 1, 100 do t[i] = string.rep(\"x\", 100000) end\nlocal s = table.concat(t)",
    ] {
        let message = fails(
            &format!("{body}\nreturn {{ ok = true }}"),
            ErrorCode::MemoryLimitExceeded,
        );
        assert_eq!(
            message,
            "the rule tried to use more than 16777216 bytes of memory"
        );
    }
}

#[test]
fn runaway_recursion_is_an_error_not_a_crash() {
    let message = fails(
        "local function f(n: number): number return f(n + 1) + 1 end\nreturn { ok = f(1) > 0 }",
        ErrorCode::RuleError,
    );
    assert!(message.contains("stack overflow"), "{message}");

    let message = fails(
        "local function f(s: string): string return (string.gsub(s, \".\", f)) end\nreturn { ok = f(\"ab\") ~= \"\" }",
        ErrorCode::RuleError,
    );
    assert!(message.contains("overflow"), "{message}");
}

#[test]
fn error_values_cannot_hang_or_flood_the_caller() {
    // An error whose __tostring never returns.
    let e = run_with(
        "error(setmetatable({}, { __tostring = function(): string while true do end end }))",
        LIMITS,
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::ExecutionLimitExceeded);

    // A megabyte of error message is cut short.
    let message = fails("error(string.rep(\"x\", 1e6))", ErrorCode::RuleError);
    assert!(message.len() < 2100, "{} bytes", message.len());
    assert!(message.ends_with("more bytes)"), "{}", &message[2000..]);
}

#[test]
fn one_evaluation_cannot_affect_the_next() {
    // Each call gets a fresh VM, so a module-level counter starts over.
    let (_dir, engine) = engine_with(
        &[(
            "r.luau",
            "--!strict\nexport type Input = { n: int }\nexport type Output = { calls: int }\n\nlocal calls = 0\n\nreturn function(input: Input): Output\n\tcalls += 1\n\treturn { calls = calls }\nend\n",
        )],
        LIMITS,
    );
    for _ in 0..3 {
        let d = engine.evaluate("r", &json!({ "n": 1 })).unwrap();
        assert_eq!(d.output, json!({ "calls": 1 }));
    }
    // And a call that ran out of memory or steps leaves the next one alone.
    let (_dir, engine) = engine_with(
        &[(
            "r.luau",
            &rule(
                "if input.n == 0 then local s = string.rep(\"x\", 1e9) end\nreturn { ok = true }",
            ),
        )],
        LIMITS,
    );
    assert_eq!(
        engine.evaluate("r", &json!({ "n": 0 })).unwrap_err().code,
        ErrorCode::MemoryLimitExceeded
    );
    assert_eq!(
        engine.evaluate("r", &json!({ "n": 1 })).unwrap().output,
        json!({ "ok": true })
    );
}

#[test]
fn a_rule_cannot_see_the_test_helpers() {
    for global in ["test", "expect", "__bree_call", "__bree_wrap"] {
        absent(global);
    }
}
