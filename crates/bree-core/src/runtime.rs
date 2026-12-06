//! The sandboxed Luau runtime. Every evaluation, from the CLI, the Rust API,
//! the HTTP server or a test, goes through [`Vm`].
//!
//! Each evaluation gets a fresh VM with:
//! - only the `table`, `string`, `math`, `utf8`, `bit32` and `buffer`
//!   libraries, minus anything that reads the clock, randomness or memory
//!   statistics, so the same input always gives the same answer;
//! - no file, network, process or environment access (Luau has none to begin
//!   with, and `os`, `print` and `loadstring` are not installed);
//! - a `require` that only resolves modules inside the rules directory;
//! - a step budget, a wall-clock backstop and a memory limit.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mlua::chunk::ChunkMode;
use mlua::{
    Error as LuaError, Function, Lua, LuaOptions, StdLib, Table, Value as LuaValue, VmState,
};
use serde_json::Value as Json;

use crate::error::{ErrorCode, EvalError, Violation};
use crate::rules::{RuleInfo, RuleSet};
use crate::value::{from_lua, to_lua, validate};

/// Execution limits for one evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Interrupt checks the VM may pass (roughly, loop iterations and calls).
    pub max_steps: u64,
    /// Memory the VM may allocate, in bytes.
    pub max_memory_bytes: usize,
    /// Wall-clock backstop for one evaluation.
    pub timeout: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_steps: 1_000_000,
            max_memory_bytes: 16 * 1024 * 1024,
            timeout: Duration::from_millis(1000),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Trip {
    Steps,
    Time,
}

/// Luau globals a rule does not get. The type checker refuses them too.
pub(crate) const REMOVED_GLOBALS: &[&str] = &[
    "print",
    "gcinfo",
    "collectgarbage",
    "getfenv",
    "setfenv",
    "loadstring",
    "os",
    "debug",
    "newproxy",
];
const LOADED_KEY: &str = "bree.loaded";
const LOADING_KEY: &str = "bree.loading";
const PRELUDE: &str = include_str!("luau/prelude.luau");
const TEST_PRELUDE: &str = include_str!("luau/test_prelude.luau");
/// Marks errors Bree raises on purpose: "\x1fbree\x1f<code>\x1f<field>\x1f<message>".
pub(crate) const MARKER: &str = "\u{1f}bree\u{1f}";

/// Evaluate a rule once, in a fresh VM.
pub(crate) fn evaluate(
    rules: &Arc<RuleSet>,
    rule: &RuleInfo,
    limits: Limits,
    input: &Json,
) -> Result<Json, EvalError> {
    let vm = Vm::new(rules, limits, false)?;
    vm.call_rule(rule, input)
}

pub(crate) struct Vm {
    pub(crate) lua: Lua,
    rules: Arc<RuleSet>,
    limits: Limits,
    tripped: Rc<Cell<Option<Trip>>>,
}

impl Vm {
    /// A fresh, sealed VM. Test VMs also get `test`, `expect`, and a
    /// `require` that returns rules wrapped so they are called the way the
    /// engine calls them.
    pub(crate) fn new(
        rules: &Arc<RuleSet>,
        limits: Limits,
        testing: bool,
    ) -> Result<Vm, EvalError> {
        let start = |e: LuaError| {
            EvalError::new(
                ErrorCode::RuleError,
                format!("could not start the rule runtime: {e}"),
            )
        };
        let libs = StdLib::TABLE
            | StdLib::STRING
            | StdLib::MATH
            | StdLib::UTF8
            | StdLib::BIT
            | StdLib::BUFFER;
        let lua = Lua::new_with(libs, LuaOptions::new()).map_err(start)?;
        let vm = Vm {
            lua,
            rules: rules.clone(),
            limits,
            tripped: Rc::new(Cell::new(None)),
        };
        vm.install(testing).map_err(start)?;
        vm.arm();
        Ok(vm)
    }

    fn install(&self, testing: bool) -> mlua::Result<()> {
        let lua = &self.lua;
        let globals = lua.globals();
        for name in REMOVED_GLOBALS {
            globals.raw_set(*name, LuaValue::Nil)?;
        }
        let math: Table = globals.raw_get("math")?;
        math.raw_set("random", LuaValue::Nil)?;
        math.raw_set("randomseed", LuaValue::Nil)?;
        lua.set_named_registry_value(LOADED_KEY, lua.create_table()?)?;
        lua.set_named_registry_value(LOADING_KEY, lua.create_table()?)?;
        lua.load(PRELUDE).set_name("=bree").exec()?;
        if testing {
            let rules = self.rules.clone();
            let limits = self.limits;
            let call = lua.create_function(move |lua, (path, input): (String, LuaValue)| {
                let Some(rule) = rules.rule_at(&path) else {
                    return Ok((
                        false,
                        LuaValue::String(lua.create_string(encode(&EvalError::new(
                            ErrorCode::RuleNotFound,
                            path,
                        )))?),
                    ));
                };
                match call_in(lua, &rules, &rule, limits, Input::Lua(input)) {
                    Ok(output) => Ok((true, to_lua(lua, &output)?)),
                    Err(e) => Ok((false, LuaValue::String(lua.create_string(encode(&e))?))),
                }
            })?;
            globals.raw_set("__bree_call", call)?;
            lua.load(TEST_PRELUDE).set_name("=bree").exec()?;
        }
        lua.sandbox(true)?;
        Ok(())
    }

    /// Start the step counter, the clock and the memory limit.
    fn arm(&self) {
        let tripped = self.tripped.clone();
        let limits = self.limits;
        let steps = Rc::new(Cell::new(0u64));
        let started = Instant::now();
        self.lua.set_interrupt(move |_| {
            let n = steps.get() + 1;
            steps.set(n);
            if n > limits.max_steps {
                tripped.set(Some(Trip::Steps));
                return Err(LuaError::runtime("bree: execution limit exceeded"));
            }
            if n.is_multiple_of(1024) && started.elapsed() > limits.timeout {
                tripped.set(Some(Trip::Time));
                return Err(LuaError::runtime("bree: execution time limit exceeded"));
            }
            Ok(VmState::Continue)
        });
        let _ = self.lua.set_memory_limit(limits.max_memory_bytes);
    }

    /// Run a module (a rule, a helper or a test file) the way `require` does.
    pub(crate) fn require(&self, path: &str) -> mlua::Result<LuaValue> {
        load_module(&self.lua, &self.rules, path)
    }

    /// Check the input, call the rule, check and convert what it returns.
    pub(crate) fn call_rule(&self, rule: &RuleInfo, input: &Json) -> Result<Json, EvalError> {
        let result = call_in(
            &self.lua,
            &self.rules,
            rule,
            self.limits,
            Input::Json(input),
        );
        // A rule that passed a limit fails, even if it caught the error with
        // `pcall` and returned something afterwards.
        match self.tripped.get() {
            Some(trip) => Err(tripped_error(trip, self.limits)),
            None => result,
        }
    }

    /// Turn a Luau error into an [`EvalError`], noticing tripped limits.
    pub(crate) fn classify(&self, error: &LuaError) -> EvalError {
        classify(error, self.tripped.get(), self.limits)
    }

    /// Whether a limit stopped this VM.
    pub(crate) fn tripped(&self) -> bool {
        self.tripped.get().is_some()
    }
}

enum Input<'a> {
    Json(&'a Json),
    Lua(LuaValue),
}

fn call_in(
    lua: &Lua,
    rules: &Arc<RuleSet>,
    rule: &RuleInfo,
    limits: Limits,
    input: Input<'_>,
) -> Result<Json, EvalError> {
    let types = &rule.types;
    let input: Json = match input {
        Input::Json(json) => {
            let violations = validate(types, types.input(), json);
            if !violations.is_empty() {
                return Err(invalid_input(rule, violations));
            }
            json.clone()
        }
        Input::Lua(value) => {
            let mut violations = Vec::new();
            match from_lua(types, types.input(), &value, "", &mut violations) {
                Some(json) if violations.is_empty() => json,
                _ => return Err(invalid_input(rule, violations)),
            }
        }
    };

    let result = (|| -> mlua::Result<LuaValue> {
        let entry = load_module(lua, rules, &rule.path)?;
        let LuaValue::Function(func) = entry else {
            return Err(LuaError::runtime(format!(
                "{} must return a function",
                rule.path
            )));
        };
        func.call::<LuaValue>(to_lua(lua, &input)?)
    })();
    let output = result.map_err(|e| classify(&e, None, limits))?;

    let mut violations = Vec::new();
    match from_lua(types, types.output(), &output, "", &mut violations) {
        Some(json) if violations.is_empty() => Ok(json),
        _ => Err(EvalError::with_violations(
            ErrorCode::InvalidOutput,
            format!(
                "{} returned something its Output type does not allow",
                rule.name
            ),
            violations,
        )),
    }
}

fn invalid_input(rule: &RuleInfo, violations: Vec<Violation>) -> EvalError {
    EvalError::with_violations(
        ErrorCode::InvalidInput,
        format!("the input does not match the Input type of {}", rule.name),
        violations,
    )
}

/// Run a module once and cache what it returns, the way `require` does.
fn load_module(lua: &Lua, rules: &Arc<RuleSet>, path: &str) -> mlua::Result<LuaValue> {
    let loaded: Table = lua.named_registry_value(LOADED_KEY)?;
    let cached: LuaValue = loaded.raw_get(path)?;
    if !cached.is_nil() {
        return Ok(cached);
    }
    let loading: Table = lua.named_registry_value(LOADING_KEY)?;
    if loading.raw_get::<bool>(path).unwrap_or(false) {
        return Err(LuaError::runtime(format!("circular require of {path}")));
    }
    let Some(bytecode) = rules.bytecode.get(path) else {
        return Err(LuaError::runtime(format!(
            "no module {path} in the rules directory"
        )));
    };
    loading.raw_set(path, true)?;

    let env = lua.create_table()?;
    let meta = lua.create_table()?;
    meta.raw_set("__index", lua.globals())?;
    env.set_metatable(Some(meta))?;
    {
        let rules = rules.clone();
        let from = path.to_string();
        let testing = path.ends_with(".test.luau");
        let require = lua.create_function(move |lua, spec: String| {
            let target = resolve(&from, &spec).map_err(LuaError::runtime)?;
            if testing && rules.rule_at(&target).is_some() {
                let wrap: Function = lua.globals().get("__bree_wrap")?;
                return wrap.call::<LuaValue>(target);
            }
            load_module(lua, &rules, &target)
        })?;
        env.raw_set("require", require)?;
    }

    let value: LuaValue = lua
        .load(&bytecode[..])
        .set_name(format!("@{path}"))
        .set_mode(ChunkMode::Binary)
        .set_environment(env)
        .call(())?;
    let stored = if value.is_nil() {
        LuaValue::Boolean(true)
    } else {
        value.clone()
    };
    loaded.raw_set(path, stored)?;
    loading.raw_set(path, LuaValue::Nil)?;
    Ok(value)
}

/// Resolve a `require` path relative to the requiring module: it starts with
/// `./` or `../` and leaves out the `.luau` extension.
pub(crate) fn resolve(from: &str, spec: &str) -> Result<String, String> {
    if !(spec.starts_with("./") || spec.starts_with("../")) {
        return Err(format!(
            "require(\"{spec}\"): paths must start with ./ or ../"
        ));
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for segment in spec.split('/') {
        match segment {
            "." | "" => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(format!("require(\"{spec}\") leaves the rules directory"));
                }
            }
            s => parts.push(s),
        }
    }
    Ok(format!("{}.luau", parts.join("/")))
}

fn tripped_error(trip: Trip, limits: Limits) -> EvalError {
    match trip {
        Trip::Steps => EvalError::new(
            ErrorCode::ExecutionLimitExceeded,
            format!("the rule ran past its limit of {} steps", limits.max_steps),
        ),
        Trip::Time => EvalError::new(
            ErrorCode::ExecutionLimitExceeded,
            format!(
                "the rule ran past its time limit of {} ms",
                limits.timeout.as_millis()
            ),
        ),
    }
}

fn classify(error: &LuaError, tripped: Option<Trip>, limits: Limits) -> EvalError {
    if let Some(trip) = tripped {
        return tripped_error(trip, limits);
    }
    if matches!(root_cause(error), LuaError::MemoryError(_)) {
        return EvalError::new(
            ErrorCode::MemoryLimitExceeded,
            format!(
                "the rule tried to use more than {} bytes of memory",
                limits.max_memory_bytes
            ),
        );
    }
    let message = message(error);
    if message.contains("bree: execution limit exceeded") {
        return tripped_error(Trip::Steps, limits);
    }
    if message.contains("bree: execution time limit exceeded") {
        return tripped_error(Trip::Time, limits);
    }
    if let Some(e) = decode(&message) {
        return e;
    }
    EvalError::new(ErrorCode::RuleError, shorten(message))
}

/// The longest error message a rule can raise, in bytes. Longer ones are
/// cut, so `error(string.rep("x", 1e6))` does not become a megabyte of
/// response or log.
const MAX_MESSAGE: usize = 2048;

fn shorten(mut message: String) -> String {
    if message.len() > MAX_MESSAGE {
        let mut end = MAX_MESSAGE;
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        let cut = message.len() - end;
        message.truncate(end);
        message.push_str(&format!("... ({cut} more bytes)"));
    }
    message
}

/// The text of a Luau error, without the stack traceback.
pub(crate) fn message(error: &LuaError) -> String {
    let text = match root_cause(error) {
        LuaError::RuntimeError(m) | LuaError::SyntaxError { message: m, .. } => m.clone(),
        other => other.to_string(),
    };
    text.split("\nstack traceback:")
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// The string form of an error, as `__bree_call` hands it to Luau.
pub(crate) fn encode(e: &EvalError) -> String {
    let (field, message) = match e.violations.first() {
        Some(v) if e.code == ErrorCode::InvalidInput || e.code == ErrorCode::InvalidOutput => {
            let more = if e.violations.len() > 1 {
                format!(" (and {} more)", e.violations.len() - 1)
            } else {
                String::new()
            };
            (v.field.clone(), format!("{}{more}", v.message))
        }
        _ => (String::new(), e.message.clone()),
    };
    format!("{MARKER}{}\u{1f}{field}\u{1f}{message}", e.code.as_str())
}

/// Read an error Bree raised on purpose, wherever it sits in a message.
pub(crate) fn decode(message: &str) -> Option<EvalError> {
    let start = message.find(MARKER)?;
    let mut parts = message[start + MARKER.len()..].splitn(3, '\u{1f}');
    let code = ErrorCode::parse(parts.next()?)?;
    let field = parts.next()?.to_string();
    let text = parts.next()?.to_string();
    Some(match code {
        ErrorCode::InvalidInput | ErrorCode::InvalidOutput
            if !field.is_empty() || !text.is_empty() =>
        {
            let summary = if code == ErrorCode::InvalidInput {
                "the input was rejected"
            } else {
                "the output was rejected"
            };
            EvalError::with_violations(
                code,
                summary,
                vec![Violation {
                    field,
                    message: text,
                }],
            )
        }
        _ => EvalError::new(code, text),
    })
}

fn root_cause(error: &LuaError) -> &LuaError {
    match error {
        LuaError::CallbackError { cause, .. } => root_cause(cause),
        LuaError::WithContext { cause, .. } => root_cause(cause),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::resolve;

    #[test]
    fn resolves_relative_requires_like_luau() {
        assert_eq!(
            resolve("shipping/eligibility.luau", "./lanes").unwrap(),
            "shipping/lanes.luau"
        );
        assert_eq!(
            resolve("shipping/eligibility.luau", "../shared/money").unwrap(),
            "shared/money.luau"
        );
        assert!(resolve("eligibility.luau", "../x").is_err());
        assert!(resolve("eligibility.luau", "lanes").is_err());
    }
}
