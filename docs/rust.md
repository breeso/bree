# Rust

```toml
[dependencies]
bree-rules = "0.1"
```

The package is `bree-rules`, because the name `bree` on crates.io belongs to an unrelated crate. Its library is `bree`, so code writes `bree::rules!` and `bree::Engine`. Do not rename the dependency: the code the macro generates refers to `::bree`.

Requires Rust 1.99 or newer and a C++ compiler. For a Laravel Rust application, see [Laravel Rust](laravel-rust.md), which builds on everything here.

## `bree::rules!`

```rust
mod rules {
    bree::rules!("rules");
}
```

The path is relative to the crate's `Cargo.toml`. While the crate compiles, the macro type checks every rule, module and test in the directory and runs every test. Each problem becomes a compile error naming the file and line; see [Getting started](getting-started.md#break-it) for what they look like.

When everything passes, it generates:

| Item | What it is |
| --- | --- |
| `rules::<rule>` | a module per rule. `billing/refunds` becomes `rules::billing::refunds` |
| `rules::<rule>::Input`, `Output` | structs for the rule's types, with every type they use: `Country`, `ServiceLimit`, and so on |
| `rules::<rule>::Rule` | a marker type implementing `bree::Rule`, for `Engine::decide::<Rule>` |
| `rules::<rule>::decide(&engine, &input)` | evaluates the rule; the same as `engine.decide::<Rule>(&input)` |
| `rules::RULES` | a `bree::Bundle`: every rule source, embedded in the binary, and each rule's fingerprint. `RULES.expected()` returns them as a `Manifest` for [`bree check --expect`](shipping-rule-changes.md) |

An inline table type is named after its field: `address: { ... }` becomes `Address`. A name the generated code already uses gets its parent's name in front, so a field `rule` holding a table becomes `InputRule`, beside the `Rule` marker. A rule cannot declare a type named `Rule` itself, nor one named like a rule in the folder beside it, since that rule becomes a module of the same name; Bree reports either as a problem.

Structs derive `Debug`, `Clone`, `PartialEq`, `Serialize` and `Deserialize`. String unions become enums that also derive `Copy`, `Eq`, `Hash` and `Ord`, and have `as_str()` and `Display` returning the Luau string: `Country::Ca.as_str() == "CA"`. Luau comments become doc comments, so your editor shows them on hover.

The crate rebuilds when a rule file changes. To rebuild when a file is added too, add a `build.rs`:

```rust
fn main() {
    println!("cargo::rerun-if-changed=rules");
}
```

## Loading rules

```rust
let engine = bree::Engine::embedded(&rules::RULES)?;
```

`Engine::embedded` loads the rules compiled into the binary. Like every engine, it checks and tests them as it loads (a few milliseconds), and returns `Err(LoadError)` listing every problem if anything fails.

For anything else, use the builder:

```rust
use std::time::Duration;

let engine = bree::Engine::builder()
    .bundle(&rules::RULES)                   // generated types: refuse rules whose types changed
    .dir("rules")                            // load from disk instead of the binary
    .reload_every(Duration::from_secs(1))    // and pick up changes; see Reloading
    .limits(bree::Limits {
        max_steps: 1_000_000,
        max_memory_bytes: 16 * 1024 * 1024,
        timeout: Duration::from_secs(1),
    })
    .on_reload(|event| { /* log it */ })
    .on_decide(|decision| { /* keep a decision log */ })
    .build()?;
```

`Engine::open("rules")` loads a directory once, without generated types; use it for tools and tests that evaluate by name.

An `Engine` is cheap to clone and safe to share between threads. Clones share the same rules, and every evaluation runs in its own VM.

## Deciding

```rust
use rules::free_shipping::{self, Country, Input};

let decision = free_shipping::decide(&engine, &Input {
    order_total_cents: 8_000,
    country: Country::Ca,
})?;

decision.output.free;   // bool
decision.digest;        // "sha256:...", the source that decided
decision.fingerprint;   // "ef6a9cd84918712d", the Input and Output types it decided under
decision.rule;          // "free_shipping"
```

For input you already have as JSON, such as a request body, use `decide_value`. Bree checks the JSON against the rule's `Input` type, so your handler needs no struct of its own, and the output is still typed:

```rust
let decision = engine.decide_value::<free_shipping::Rule>(body)?;
```

To evaluate by name, with JSON in and out:

```rust
let decision = engine.evaluate("free_shipping", &serde_json::json!({
    "order_total_cents": 8000,
    "country": "CA",
}))?;
```

`evaluate_expecting(rule, Some(fingerprint), &input)` does the same but fails with `types_mismatch` unless the loaded rule has that fingerprint. It is for callers that generated their own types from the rules, such as other languages.

### From async code

Every call above runs the rule on the calling thread, and returns when the rule does: about 0.14 ms for a typical rule ([Cost](runtime.md#cost)). In an async handler, a call that short is fine to make directly. A rule that can run long, up to its time limit, holds up the async worker while it does, and so does a burst of calls. For those, move the call to Tokio's blocking pool:

```rust
let engine = engine.clone();
let decision = tokio::task::spawn_blocking(move || free_shipping::decide(&engine, &input)).await??;
```

Laravel Rust applications get this as `Bree::decide_async` ([Laravel Rust](laravel-rust.md#blocking-or-async)).

## Keeping a decision log

`Builder::on_decide` calls your hook after every successful decision, on the thread that made it, with what a decision log needs:

```rust
let engine = bree::Engine::builder()
    .bundle(&rules::RULES)
    .on_decide(|d| {
        // d.rule, d.digest, d.fingerprint, d.input and d.output (JSON), d.duration
        tracing::info!(rule = d.rule, digest = d.digest, fingerprint = d.fingerprint, ms = d.duration.as_secs_f64() * 1000.0, "decided");
    })
    .build()?;
```

Evaluations that fail do not call it; their error goes to the caller. Without a hook, a decision costs nothing extra.

The hook sees the input and output as they are, personal data included. Redact what you must not store before you store it: Bree does not know which fields are sensitive. The caller waits for the hook, so keep it quick, and send slow writes such as database inserts to a channel or a queue.

## Errors

Evaluations fail with a `bree::EvalError`:

```rust
match free_shipping::decide(&engine, &input) {
    Ok(decision) => { /* ... */ }
    Err(e) if e.code == bree::ErrorCode::InvalidInput => {
        for v in &e.violations {
            println!("{}: {}", v.field, v.message);
        }
    }
    Err(e) => return Err(e.into()),
}
```

`EvalError` has a `code`, a `message`, and `violations` for `invalid_input` and `invalid_output`. It serializes to the JSON every integration uses, and `code.http_status()` gives the status `bree serve` would answer with. The codes are listed in [The runtime](runtime.md#errors).

## Inspecting rules

| | |
| --- | --- |
| `engine.rules()` | every loaded rule: name, digest, fingerprint |
| `engine.rule(name)` | one rule, with its types |
| `engine.reload()` | look for changes now; `Ok(true)` if new rules were loaded. Reloads take turns, so concurrent calls never install older files over newer ones |
| `engine.last_reload_error()` | why the latest change was refused, until one is accepted |
| `bree::check_dir(path, limits)` | check and test a directory without loading it, as `bree check` does |
