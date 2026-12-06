//! The Bree engine behind a C ABI. `include/bree.h` declares these
//! functions; bree-go links the static library with cgo.
//!
//! Everything crosses as UTF-8 JSON. Every `char *` this library returns is
//! owned by the caller and must be released with [`bree_free`]. No function
//! unwinds into the caller: a panic becomes an error value.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bree_core::{Engine, ErrorCode, EvalError, Limits, LoadError, Problem, ReloadEvent};
use serde::Deserialize;
use serde_json::{Value, json};

/// An engine and the reload events not yet taken by the caller.
pub struct BreeEngine {
    engine: Engine,
    events: Arc<Mutex<Vec<Value>>>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct OpenOptions {
    /// Labels problems; the path of the rules directory as the caller sees it.
    #[serde(default)]
    root: Option<String>,
    /// Rule sources by path under `root`. Used unless `dir` is set.
    #[serde(default)]
    files: Option<BTreeMap<String, String>>,
    /// Load from this directory instead of `files`.
    #[serde(default)]
    dir: Option<String>,
    /// With `dir`: look for changes this often. 0 or missing loads once.
    #[serde(default)]
    reload_ms: u64,
    /// The rules the caller was built against.
    #[serde(default)]
    expect: Vec<Expect>,
    #[serde(default)]
    limits: Option<LimitOptions>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expect {
    name: String,
    fingerprint: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitOptions {
    max_steps: Option<u64>,
    max_memory_bytes: Option<usize>,
    timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GenerateOptions {
    root: String,
    package: String,
    files: BTreeMap<String, String>,
}

fn string_out(value: &Value) -> *mut c_char {
    let text = serde_json::to_string(value).unwrap_or_else(|_| "{}".into());
    // JSON never holds a raw NUL (it is escaped as \u0000).
    CString::new(text)
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// `ptr` is null or a NUL-terminated string valid for the call.
unsafe fn str_in<'a>(ptr: *const c_char, what: &str) -> Result<Option<&'a str>, String> {
    if ptr.is_null() {
        return Ok(None);
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map(Some)
        .map_err(|_| format!("{what} is not UTF-8"))
}

fn problems_json(problems: &[Problem]) -> Value {
    json!({ "problems": problems, "message": LoadError(problems.to_vec()).to_string() })
}

/// Run `f`, turning a panic into `fallback()`. The fallback is built only when
/// there is a panic: an eagerly built string would leak on every call.
fn guard<T>(fallback: impl FnOnce() -> T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| fallback())
}

fn panic_error() -> *mut c_char {
    string_out(
        &json!({ "error": EvalError::new(ErrorCode::RuleError, "the engine panicked; this is a bug in Bree") }),
    )
}

/// The library version, such as `"0.1.0"`, which `BREE_VERSION` in
/// `include/bree.h` must match. Static: do not free.
#[unsafe(no_mangle)]
pub extern "C" fn bree_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

/// Release a string this library returned. Null is ignored.
///
/// # Safety
/// `ptr` is null or came from this library and was not freed before.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bree_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(unsafe { CString::from_raw(ptr) });
    }
}

/// Load rules, type check them and run their tests. `options` is JSON:
/// `{"root", "files" | "dir", "reload_ms", "expect": [{"name", "fingerprint"}], "limits"}`.
///
/// Returns the engine, or null with `*error` set to
/// `{"problems": [...], "message": "..."}` (free it with [`bree_free`]).
///
/// # Safety
/// `options` is a NUL-terminated string; `error` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bree_open(
    options: *const c_char,
    error: *mut *mut c_char,
) -> *mut BreeEngine {
    let fail = |value: Value| {
        if !error.is_null() {
            unsafe { *error = string_out(&value) };
        }
        std::ptr::null_mut()
    };
    let result = guard(
        || {
            Err(
                json!({ "problems": [], "message": "the engine panicked while loading; this is a bug in Bree" }),
            )
        },
        || {
            let text = unsafe { str_in(options, "options") }
                .map_err(|m| json!({ "problems": [], "message": m }))?
                .unwrap_or("{}");
            let options: OpenOptions = serde_json::from_str(text)
                .map_err(|e| json!({ "problems": [], "message": format!("bad options: {e}") }))?;
            open(options).map_err(|e| problems_json(&e.0))
        },
    );
    match result {
        Ok(engine) => Box::into_raw(Box::new(engine)),
        Err(value) => fail(value),
    }
}

fn open(options: OpenOptions) -> Result<BreeEngine, LoadError> {
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let mut builder = Engine::builder();
    if let Some(dir) = options.dir {
        builder = builder.dir(dir);
        if options.reload_ms > 0 {
            let queue = events.clone();
            builder = builder.reload_every(Duration::from_millis(options.reload_ms)).on_reload(move |event| {
                let value = match event {
                    ReloadEvent::Loaded { changed, removed } => json!({ "kind": "loaded", "changed": changed, "removed": removed }),
                    ReloadEvent::Refused(error) => json!({ "kind": "refused", "problems": error.0, "message": error.to_string() }),
                };
                let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
                // Keep the newest events if nobody is reading them.
                if queue.len() >= 100 {
                    queue.remove(0);
                }
                queue.push(value);
            });
        }
    } else {
        let root = options.root.clone().unwrap_or_else(|| "rules".into());
        builder = builder.files(root, options.files.unwrap_or_default());
    }
    for e in options.expect {
        builder = builder.expect(e.name, e.fingerprint);
    }
    if let Some(l) = options.limits {
        let mut limits = Limits::default();
        if let Some(v) = l.max_steps {
            limits.max_steps = v;
        }
        if let Some(v) = l.max_memory_bytes {
            limits.max_memory_bytes = v;
        }
        if let Some(v) = l.timeout_ms {
            limits.timeout = Duration::from_millis(v);
        }
        builder = builder.limits(limits);
    }
    Ok(BreeEngine {
        engine: builder.build()?,
        events,
    })
}

/// Free an engine. Null is ignored. Its reload thread stops.
///
/// # Safety
/// `engine` is null or came from [`bree_open`] and was not freed before.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bree_close(engine: *mut BreeEngine) {
    if !engine.is_null() {
        drop(unsafe { Box::from_raw(engine) });
    }
}

/// Evaluate `rule` with `input` (JSON, `input_len` bytes). With a non-null
/// `fingerprint`, refuse with `types_mismatch` unless the rule's types match.
///
/// Returns `{"rule", "digest", "fingerprint", "output"}` or
/// `{"error": {"code", "message", "violations"?}}`.
///
/// # Safety
/// `engine` came from [`bree_open`]; `rule` is a NUL-terminated string;
/// `fingerprint` is null or NUL-terminated; `input` points to `input_len`
/// readable bytes. Safe to call from many threads at once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bree_evaluate(
    engine: *const BreeEngine,
    rule: *const c_char,
    fingerprint: *const c_char,
    input: *const u8,
    input_len: usize,
) -> *mut c_char {
    guard(panic_error, || {
        let engine = unsafe { &*engine };
        let result = (|| {
            let rule = unsafe { str_in(rule, "the rule name") }
                .map_err(|m| EvalError::new(ErrorCode::InvalidRequest, m))?
                .ok_or_else(|| EvalError::new(ErrorCode::InvalidRequest, "no rule named"))?;
            let fingerprint = unsafe { str_in(fingerprint, "the fingerprint") }
                .map_err(|m| EvalError::new(ErrorCode::InvalidRequest, m))?;
            let bytes = if input.is_null() {
                &[][..]
            } else {
                unsafe { std::slice::from_raw_parts(input, input_len) }
            };
            let input: Value = serde_json::from_slice(bytes).map_err(|e| {
                EvalError::new(
                    ErrorCode::InvalidRequest,
                    format!("the input is not JSON: {e}"),
                )
            })?;
            engine.engine.evaluate_expecting(rule, fingerprint, &input)
        })();
        match result {
            Ok(decision) => string_out(&serde_json::to_value(decision).unwrap_or(Value::Null)),
            Err(error) => string_out(&json!({ "error": error })),
        }
    })
}

/// The loaded rules: `[{"name", "digest", "fingerprint"}]`.
///
/// # Safety
/// `engine` came from [`bree_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bree_rules(engine: *const BreeEngine) -> *mut c_char {
    guard(
        || string_out(&json!([])),
        || {
            let engine = unsafe { &*engine };
            string_out(&serde_json::to_value(engine.engine.rules()).unwrap_or(Value::Null))
        },
    )
}

/// Take the reload events since the last call, oldest first:
/// `[{"kind": "loaded", "changed", "removed"} | {"kind": "refused", "problems", "message"}]`.
///
/// # Safety
/// `engine` came from [`bree_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bree_take_events(engine: *const BreeEngine) -> *mut c_char {
    guard(
        || string_out(&json!([])),
        || {
            let engine = unsafe { &*engine };
            let events =
                std::mem::take(&mut *engine.events.lock().unwrap_or_else(|e| e.into_inner()));
            string_out(&Value::Array(events))
        },
    )
}

/// Type check rule sources and run their tests, as `bree check` does.
/// `files` is JSON: `{"root", "files": {path: source}}`. Returns
/// `{"ok", "rules": [...], "problems": [...], "tests": [...]}`.
///
/// # Safety
/// `files` is a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bree_check(files: *const c_char) -> *mut c_char {
    guard(
        || {
            string_out(
                &json!({ "ok": false, "problems": [{ "file": "", "line": null, "message": "the checker panicked; this is a bug in Bree" }] }),
            )
        },
        || {
            #[derive(Deserialize)]
            struct Request {
                root: String,
                files: BTreeMap<String, String>,
            }
            let request: Result<Request, String> = unsafe { str_in(files, "the request") }
                .and_then(|t| {
                    serde_json::from_str(t.unwrap_or("{}")).map_err(|e| format!("bad request: {e}"))
                });
            let request = match request {
                Ok(r) => r,
                Err(m) => {
                    return string_out(
                        &json!({ "ok": false, "problems": [{ "file": "", "line": null, "message": m }] }),
                    );
                }
            };
            let report =
                bree_core::check_files(bree_core::rules::select(request.files), Limits::default());
            let root = request.root;
            let rules: Vec<Value> = report
            .rules
            .iter()
            .flat_map(|r| r.rules.values())
            .map(|r| json!({ "name": r.name, "file": bree_core::join(&root, &r.path), "digest": r.digest, "fingerprint": r.fingerprint }))
            .collect();
            let mut problems = LoadError::under(&root, report.problems.clone()).0;
            problems.extend(report.tests.iter().filter(|t| !t.passed()).map(|t| {
                Problem::at(
                    bree_core::join(&root, &t.file),
                    t.failure.as_ref().and_then(|f| f.line),
                    t.summary(),
                )
            }));
            let tests: Vec<Value> = report
            .tests
            .iter()
            .map(|t| json!({ "file": bree_core::join(&root, &t.file), "name": t.name, "passed": t.passed(), "failure": t.failure }))
            .collect();
            string_out(
                &json!({ "ok": report.ok(), "rules": rules, "problems": problems, "tests": tests }),
            )
        },
    )
}

/// Check rule sources (types and tests) and, if they pass, generate Go
/// for them. `options` is JSON: `{"root", "package", "files": {path: source}}`,
/// where `root` is the rules directory relative to the generated file.
/// Returns `{"code": "..."}` or `{"problems": [...], "message"}`.
///
/// # Safety
/// `options` is a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bree_generate_go(options: *const c_char) -> *mut c_char {
    guard(
        || {
            string_out(
                &json!({ "problems": [], "message": "the generator panicked; this is a bug in Bree" }),
            )
        },
        || {
            let options: Result<GenerateOptions, String> = unsafe { str_in(options, "options") }
                .and_then(|t| {
                    serde_json::from_str(t.unwrap_or("{}")).map_err(|e| format!("bad options: {e}"))
                });
            let options = match options {
                Ok(o) => o,
                Err(m) => return string_out(&json!({ "problems": [], "message": m })),
            };
            let report =
                bree_core::check_files(bree_core::rules::select(options.files), Limits::default());
            match report.into_result(&options.root) {
                Ok(rules) => string_out(
                    &json!({ "code": bree_core::codegen::go(&rules, &options.package, &options.root) }),
                ),
                Err(e) => string_out(&problems_json(&e.0)),
            }
        },
    )
}
