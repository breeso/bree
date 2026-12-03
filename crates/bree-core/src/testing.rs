//! Running `*.test.luau` files.
//!
//! A test file declares tests with `test(name, function() ... end)` and
//! checks values with `expect(value).toEqual(...)`. Requiring a rule from a
//! test returns the rule as the engine calls it: the input is checked against
//! `Input`, the output against `Output`, and both cross the same conversion
//! as a real decision. Each test runs in a fresh VM under the same limits as
//! an evaluation.

use std::sync::{Arc, OnceLock};

use mlua::{Function, Table, Value as LuaValue};
use regex::Regex;
use serde::Serialize;

use crate::ErrorCode;
use crate::rules::RuleSet;
use crate::runtime::{Limits, Vm, decode, message};

/// The outcome of one test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestResult {
    /// The test file, relative to the rules directory.
    pub file: String,
    pub name: String,
    /// `None` when the test passed.
    pub failure: Option<Failure>,
}

impl TestResult {
    pub fn passed(&self) -> bool {
        self.failure.is_none()
    }

    /// `test "name" failed`, then the reason indented on the lines below.
    pub fn summary(&self) -> String {
        match &self.failure {
            None => format!("test \"{}\" passed", self.name),
            Some(f) => {
                let reason: Vec<String> = f.message.lines().map(|l| format!("    {l}")).collect();
                format!(
                    "test \"{}\" failed
{}",
                    self.name,
                    reason.join(
                        "
"
                    )
                )
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Failure {
    /// The line in the test file, when known.
    pub line: Option<u32>,
    pub message: String,
}

/// Run every test file. Results are in file order, then declaration order.
pub fn run_tests(rules: &Arc<RuleSet>, limits: Limits) -> Vec<TestResult> {
    let mut results = Vec::new();
    for file in &rules.tests {
        run_file(rules, limits, file, &mut results);
    }
    results
}

fn run_file(rules: &Arc<RuleSet>, limits: Limits, file: &str, results: &mut Vec<TestResult>) {
    let fail = |name: &str, line: Option<u32>, message: String| TestResult {
        file: file.to_string(),
        name: name.to_string(),
        failure: Some(Failure { line, message }),
    };
    // Load the file once to learn how many tests it declares.
    let names = match declared(rules, limits, file) {
        Ok(names) => names,
        Err(message) => {
            let (line, message) = locate(file, &message);
            results.push(fail("(loading the test file)", line, message));
            return;
        }
    };
    for (index, name) in names.iter().enumerate() {
        let outcome = (|| -> Result<(), String> {
            let vm = Vm::new(rules, limits, true).map_err(|e| e.to_string())?;
            vm.require(file).map_err(|e| describe(&vm, &e))?;
            let tests: Function = vm
                .lua
                .globals()
                .get("__bree_tests")
                .map_err(|e| e.to_string())?;
            let tests: Table = tests.call(()).map_err(|e| e.to_string())?;
            let test: Table = tests.raw_get(index + 1).map_err(|e| e.to_string())?;
            let body: Function = test.raw_get("body").map_err(|e| e.to_string())?;
            body.call::<LuaValue>(())
                .map(|_| ())
                .map_err(|e| describe(&vm, &e))
        })();
        results.push(match outcome {
            Ok(()) => TestResult {
                file: file.to_string(),
                name: name.clone(),
                failure: None,
            },
            Err(message) => {
                let (line, message) = locate(file, &message);
                fail(name, line, message)
            }
        });
    }
}

fn declared(rules: &Arc<RuleSet>, limits: Limits, file: &str) -> Result<Vec<String>, String> {
    let vm = Vm::new(rules, limits, true).map_err(|e| e.to_string())?;
    vm.require(file).map_err(|e| describe(&vm, &e))?;
    let tests: Function = vm
        .lua
        .globals()
        .get("__bree_tests")
        .map_err(|e| e.to_string())?;
    let tests: Table = tests.call(()).map_err(|e| e.to_string())?;
    let mut names = Vec::new();
    for i in 1..=tests.raw_len() {
        let test: Table = tests.raw_get(i).map_err(|e| e.to_string())?;
        names.push(test.raw_get::<String>("name").map_err(|e| e.to_string())?);
    }
    Ok(names)
}

/// A readable message for an error raised in a test: a failed expectation
/// as it is ("expected true, got false"), an error from the rule with its
/// code, and the position in the test file when there is one.
fn describe(vm: &Vm, error: &mlua::Error) -> String {
    let e = vm.classify(error);
    if vm.tripped()
        || matches!(
            e.code,
            ErrorCode::MemoryLimitExceeded | ErrorCode::ExecutionLimitExceeded
        )
    {
        return format!("{}: {}", e.code, e.message);
    }
    let text = message(error);
    let Some(inner) = decode(&text) else {
        return text;
    };
    let position = position_regex()
        .find(&text)
        .map(|m| m.as_str().to_string())
        .unwrap_or_default();
    let detail = match inner.violations.first() {
        Some(v) if !v.field.is_empty() => format!("{}: {}: {}", inner.code, v.field, v.message),
        Some(v) => format!("{}: {}", inner.code, v.message),
        None => format!("{}: {}", inner.code, inner.message),
    };
    format!("{position}{detail}")
}

fn position_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[^\n:]+\.luau:\d+: ").unwrap())
}

/// Split "file.test.luau:12: message" into the line and the message, when
/// the position is in the test file itself.
fn locate(file: &str, message: &str) -> (Option<u32>, String) {
    let prefix = format!("{file}:");
    if let Some(rest) = message.strip_prefix(&prefix)
        && let Some((line, text)) = rest.split_once(": ")
        && let Ok(line) = line.parse()
    {
        return (Some(line), text.to_string());
    }
    (None, message.to_string())
}
