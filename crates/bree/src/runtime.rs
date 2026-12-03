//! The sandboxed Luau runtime. Every evaluation, whether it comes from the
//! CLI, the Rust API or the HTTP server, goes through [`evaluate`].
//!
//! Each evaluation gets a fresh VM with:
//! - only the `table`, `string`, `math`, `utf8`, `bit32` and `buffer`
//!   libraries, minus anything that reads the clock, randomness or memory
//!   statistics, so the same input always gives the same answer;
//! - no file, network, process or environment access (Luau has none to begin
//!   with, and `os`, `print` and `loadstring` are not installed);
//! - a `require` that only resolves modules inside the policy;
//! - a step budget, a wall-clock backstop and a memory limit.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use mlua::chunk::ChunkMode;
use mlua::{Error as LuaError, Lua, LuaOptions, StdLib, Table, Value as LuaValue, VmState};
use serde_json::{Map, Number, Value as Json};

use crate::contract::Contract;
use crate::error::{ErrorCode, EvalError};
use crate::policy::{Limits, Revision};
use crate::schema::{Kind, Schema, Violation};

#[derive(Debug, Clone, Copy)]
enum Trip {
    Steps,
    Time,
}

const REMOVED_GLOBALS: &[&str] = &["print", "gcinfo", "collectgarbage", "getfenv", "setfenv", "loadstring", "os", "debug", "newproxy"];
const LOADED_KEY: &str = "bree.loaded";
const LOADING_KEY: &str = "bree.loading";

/// Evaluate one revision against one input. The input is checked against the
/// input contract first and the output against the output contract after.
pub fn evaluate(revision: &Arc<Revision>, contract: &Contract, limits: Limits, input: &Json) -> Result<Json, EvalError> {
    let violations = contract.input.validate(input);
    if !violations.is_empty() {
        return Err(EvalError::with_violations(
            ErrorCode::InvalidInput,
            format!("the input does not match the {} contract, version {}", contract.policy, contract.version),
            violations,
        ));
    }

    let tripped: Rc<Cell<Option<Trip>>> = Rc::new(Cell::new(None));
    let lua = sandbox().map_err(|e| EvalError::new(ErrorCode::PolicyError, format!("could not start the policy runtime: {e}")))?;

    let steps = Rc::new(Cell::new(0u64));
    let started = Instant::now();
    {
        let tripped = tripped.clone();
        let steps = steps.clone();
        lua.set_interrupt(move |_| {
            let n = steps.get() + 1;
            steps.set(n);
            if n > limits.max_steps {
                tripped.set(Some(Trip::Steps));
                return Err(LuaError::runtime("bree: execution limit exceeded"));
            }
            if n % 1024 == 0 && started.elapsed() > limits.timeout {
                tripped.set(Some(Trip::Time));
                return Err(LuaError::runtime("bree: execution time limit exceeded"));
            }
            Ok(VmState::Continue)
        });
    }
    let _ = lua.set_memory_limit(limits.max_memory_bytes);

    let result = (|| -> mlua::Result<LuaValue> {
        let entry = load_module(&lua, revision, &revision.entry_module())?;
        let LuaValue::Function(func) = entry else {
            return Err(LuaError::runtime(format!("{} must return a function", revision.entry_module())));
        };
        let arg = to_lua(&lua, input)?;
        func.call::<LuaValue>(arg)
    })();

    let output = match result {
        Ok(value) => value,
        Err(e) => return Err(classify(&e, tripped.get(), limits)),
    };

    let mut violations = Vec::new();
    let json = from_lua(&output, &contract.output, "", &mut violations);
    if violations.is_empty() {
        if let Some(json) = &json {
            violations = contract.output.validate(json);
        }
    }
    match json {
        Some(json) if violations.is_empty() => Ok(json),
        _ => Err(EvalError::with_violations(
            ErrorCode::InvalidOutput,
            format!("revision {} returned output that does not match the {} contract, version {}", revision.id, contract.policy, contract.version),
            violations,
        )),
    }
}

fn sandbox() -> mlua::Result<Lua> {
    let libs = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8 | StdLib::BIT | StdLib::BUFFER;
    let lua = Lua::new_with(libs, LuaOptions::new())?;
    let globals = lua.globals();
    for name in REMOVED_GLOBALS {
        globals.raw_set(*name, LuaValue::Nil)?;
    }
    let math: Table = globals.raw_get("math")?;
    math.raw_set("random", LuaValue::Nil)?;
    math.raw_set("randomseed", LuaValue::Nil)?;
    lua.set_named_registry_value(LOADED_KEY, lua.create_table()?)?;
    lua.set_named_registry_value(LOADING_KEY, lua.create_table()?)?;
    lua.sandbox(true)?;
    Ok(lua)
}

/// Run a module once and cache what it returns, the way `require` does.
fn load_module(lua: &Lua, revision: &Arc<Revision>, path: &str) -> mlua::Result<LuaValue> {
    let loaded: Table = lua.named_registry_value(LOADED_KEY)?;
    let cached: LuaValue = loaded.raw_get(path)?;
    if !cached.is_nil() {
        return Ok(cached);
    }
    let loading: Table = lua.named_registry_value(LOADING_KEY)?;
    if loading.raw_get::<bool>(path).unwrap_or(false) {
        return Err(LuaError::runtime(format!("circular require of {path}")));
    }
    let Some(module) = revision.modules.get(path) else {
        return Err(LuaError::runtime(format!("module {path} is not part of revision {}", revision.id)));
    };
    loading.raw_set(path, true)?;

    let env = lua.create_table()?;
    let meta = lua.create_table()?;
    meta.raw_set("__index", lua.globals())?;
    env.set_metatable(Some(meta))?;
    {
        let revision = revision.clone();
        let from = path.to_string();
        let require = lua.create_function(move |lua, spec: String| {
            let target = resolve(&from, &spec).map_err(LuaError::runtime)?;
            load_module(lua, &revision, &target)
        })?;
        env.raw_set("require", require)?;
    }

    let value: LuaValue = lua
        .load(&module.bytecode[..])
        .set_name(format!("@{path}"))
        .set_mode(ChunkMode::Binary)
        .set_environment(env)
        .call(())?;
    let stored = if value.is_nil() { LuaValue::Boolean(true) } else { value.clone() };
    loaded.raw_set(path, stored)?;
    loading.raw_set(path, LuaValue::Nil)?;
    Ok(value)
}

/// Resolve a `require` path the same way `luau-analyze` does: relative to the
/// requiring module, starting with `./` or `../`, without the extension.
pub(crate) fn resolve(from: &str, spec: &str) -> Result<String, String> {
    if !(spec.starts_with("./") || spec.starts_with("../")) {
        return Err(format!("require(\"{spec}\"): paths must start with ./ or ../"));
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for segment in spec.split('/') {
        match segment {
            "." | "" => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(format!("require(\"{spec}\") leaves the policy directory"));
                }
            }
            s => parts.push(s),
        }
    }
    Ok(format!("{}.luau", parts.join("/")))
}

fn classify(error: &LuaError, tripped: Option<Trip>, limits: Limits) -> EvalError {
    match tripped {
        Some(Trip::Steps) => {
            return EvalError::new(
                ErrorCode::ExecutionLimitExceeded,
                format!("the policy ran past its limit of {} steps", limits.max_steps),
            );
        }
        Some(Trip::Time) => {
            return EvalError::new(
                ErrorCode::ExecutionLimitExceeded,
                format!("the policy ran past its time limit of {} ms", limits.timeout.as_millis()),
            );
        }
        None => {}
    }
    let root = root_cause(error);
    if matches!(root, LuaError::MemoryError(_)) {
        return EvalError::new(
            ErrorCode::MemoryLimitExceeded,
            format!("the policy tried to use more than {} bytes of memory", limits.max_memory_bytes),
        );
    }
    let message = match root {
        LuaError::RuntimeError(m) | LuaError::SyntaxError { message: m, .. } => m.clone(),
        other => other.to_string(),
    };
    let message = message.split("\nstack traceback:").next().unwrap_or_default().trim().to_string();
    EvalError::new(ErrorCode::PolicyError, message)
}

fn root_cause(error: &LuaError) -> &LuaError {
    match error {
        LuaError::CallbackError { cause, .. } => root_cause(cause),
        LuaError::WithContext { cause, .. } => root_cause(cause),
        other => other,
    }
}

fn to_lua(lua: &Lua, value: &Json) -> mlua::Result<LuaValue> {
    Ok(match value {
        Json::Null => LuaValue::Nil,
        Json::Bool(b) => LuaValue::Boolean(*b),
        Json::Number(n) => LuaValue::Number(n.as_f64().unwrap_or(f64::NAN)),
        Json::String(s) => LuaValue::String(lua.create_string(s)?),
        Json::Array(items) => {
            let t = lua.create_table_with_capacity(items.len(), 0)?;
            for (i, item) in items.iter().enumerate() {
                t.raw_set(i + 1, to_lua(lua, item)?)?;
            }
            LuaValue::Table(t)
        }
        Json::Object(map) => {
            let t = lua.create_table_with_capacity(0, map.len())?;
            for (k, v) in map {
                t.raw_set(k.as_str(), to_lua(lua, v)?)?;
            }
            LuaValue::Table(t)
        }
    })
}

fn lua_type(value: &LuaValue) -> &'static str {
    match value {
        LuaValue::Nil => "nil",
        LuaValue::Boolean(_) => "a boolean",
        LuaValue::Integer(_) | LuaValue::Number(_) => "a number",
        LuaValue::String(_) => "a string",
        LuaValue::Table(_) => "a table",
        LuaValue::Function(_) => "a function",
        _ => "an unsupported value",
    }
}

/// Convert what the policy returned into JSON, using the output schema to
/// tell arrays from objects and integers from numbers.
fn from_lua(value: &LuaValue, schema: &Schema, path: &str, out: &mut Vec<Violation>) -> Option<Json> {
    let mut fail = |message: String| {
        out.push(Violation { path: path.to_string(), message });
        None
    };
    match (&schema.kind, value) {
        (Kind::Object(object), LuaValue::Table(table)) => {
            let mut map = Map::new();
            for (name, child) in &object.properties {
                let v: LuaValue = table.raw_get(name.as_str()).unwrap_or(LuaValue::Nil);
                if v.is_nil() {
                    continue;
                }
                if let Some(json) = from_lua(&v, child, &format!("{path}/{name}"), out) {
                    map.insert(name.clone(), json);
                }
            }
            for pair in table.pairs::<LuaValue, LuaValue>() {
                let Ok((key, v)) = pair else { continue };
                let key = match &key {
                    LuaValue::String(s) => s.to_string_lossy().to_string(),
                    other => {
                        out.push(Violation { path: path.to_string(), message: format!("has a key that is {}, not a string", lua_type(other)) });
                        continue;
                    }
                };
                if object.properties.iter().any(|(n, _)| *n == key) {
                    continue;
                }
                if !object.additional_properties {
                    out.push(Violation { path: format!("{path}/{key}"), message: "is not allowed by the contract".into() });
                } else if let Some(json) = untyped(&v) {
                    map.insert(key, json);
                }
            }
            Some(Json::Object(map))
        }
        (Kind::Array(array), LuaValue::Table(table)) => {
            let len = table.raw_len();
            let mut items = Vec::with_capacity(len);
            for i in 1..=len {
                let v: LuaValue = table.raw_get(i).unwrap_or(LuaValue::Nil);
                if let Some(json) = from_lua(&v, &array.items, &format!("{path}/{}", i - 1), out) {
                    items.push(json);
                }
            }
            Some(Json::Array(items))
        }
        (Kind::String(_), LuaValue::String(s)) => match s.to_str() {
            Ok(s) => Some(Json::String(s.to_string())),
            Err(_) => fail("must be valid UTF-8".into()),
        },
        (Kind::Integer(_), LuaValue::Integer(i)) => Some(Json::Number((*i).into())),
        (Kind::Integer(_), LuaValue::Number(n)) => {
            if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 {
                Some(Json::Number((*n as i64).into()))
            } else {
                fail("must be an integer".into())
            }
        }
        (Kind::Number(_), LuaValue::Integer(i)) => Some(Json::Number((*i).into())),
        (Kind::Number(_), LuaValue::Number(n)) => match Number::from_f64(*n) {
            Some(n) => Some(Json::Number(n)),
            None => fail("must be a finite number".into()),
        },
        (Kind::Boolean, LuaValue::Boolean(b)) => Some(Json::Bool(*b)),
        (kind, other) => {
            let expected = match kind {
                Kind::Object(_) => "a table",
                Kind::Array(_) => "an array table",
                Kind::String(_) => "a string",
                Kind::Integer(_) => "an integer",
                Kind::Number(_) => "a number",
                Kind::Boolean => "a boolean",
            };
            let got = if other.is_nil() { "nothing (nil)" } else { lua_type(other) };
            fail(format!("must be {expected}, got {got}"))
        }
    }
}

/// Values under keys the contract does not declare (only kept when the
/// contract allows additional properties).
fn untyped(value: &LuaValue) -> Option<Json> {
    match value {
        LuaValue::Boolean(b) => Some(Json::Bool(*b)),
        LuaValue::Integer(i) => Some(Json::Number((*i).into())),
        LuaValue::Number(n) => Number::from_f64(*n).map(Json::Number),
        LuaValue::String(s) => s.to_str().ok().map(|s| Json::String(s.to_string())),
        LuaValue::Table(t) => {
            let len = t.raw_len();
            if len > 0 {
                Some(Json::Array((1..=len).filter_map(|i| untyped(&t.raw_get(i).unwrap_or(LuaValue::Nil))).collect()))
            } else {
                let mut map = Map::new();
                for (k, v) in t.pairs::<String, LuaValue>().flatten() {
                    if let Some(v) = untyped(&v) {
                        map.insert(k, v);
                    }
                }
                Some(Json::Object(map))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::resolve;

    #[test]
    fn resolves_relative_requires_like_luau() {
        assert_eq!(resolve("revisions/r1/policy.luau", "./rules").unwrap(), "revisions/r1/rules.luau");
        assert_eq!(resolve("revisions/r1/policy.luau", "../../contracts/v1/types").unwrap(), "contracts/v1/types.luau");
        assert!(resolve("revisions/r1/policy.luau", "../../../x").is_err());
        assert!(resolve("revisions/r1/policy.luau", "rules").is_err());
    }
}
