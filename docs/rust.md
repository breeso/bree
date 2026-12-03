# The Rust API

The `bree` crate is the engine every other part of Bree uses. Embed it to evaluate policies inside your own process, with no server to run. For a Laravel Rust application, [`bree-laravel`](laravel-rust.md) wraps it in a service provider.

## Add it

Bree is not on crates.io yet. Depend on it from Git:

```toml
[dependencies]
bree = { git = "https://github.com/breeso/bree" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
```

While the repository is private, Cargo has to fetch it with your Git credentials. Set `CARGO_NET_GIT_FETCH_WITH_CLI=true`, or add this to `.cargo/config.toml`:

```toml
[net]
git-fetch-with-cli = true
```

Bree builds the Luau VM from source, so the machine building your application needs a C++ compiler.

## Generate bindings

Generate Rust types for the contract you call, and commit the file:

```bash
bree bindings --policy shipment_eligibility --lang rust --out src/shipment_eligibility.rs
```

The file holds a serde type for every object and enum in the contract, plus a `Contract` marker that ties them to the policy name and contract version:

```rust
pub struct Contract;

impl bree::Contract for Contract {
    const POLICY: &'static str = "shipment_eligibility";
    const VERSION: u32 = 1;
    type Input = Input;
    type Output = Output;
}
```

In CI, `bree bindings ... --out src/shipment_eligibility.rs --check` exits with status 1 if the file no longer matches the contract.

## Evaluate

```rust
use bree::{Engine, EngineOptions};
use std::time::Duration;

use crate::shipment_eligibility::{Contract, Input, Reason, Service, ServiceLimit};

let engine = Engine::open_with("policies", EngineOptions { reload_interval: Some(Duration::from_secs(1)) })?;

let decision = engine.decide::<Contract>(&Input {
    origin_postal_prefix: "M5V".into(),
    destination_postal_prefix: "H2X".into(),
    weight_grams: 2_500,
    service: Service::Standard,
    service_limits: vec![ServiceLimit {
        service: Service::Standard,
        max_weight_grams: 30_000,
        origin_prefixes: vec!["M".into()],
        destination_prefixes: vec!["H".into()],
    }],
})?;

match decision.output.reason {
    Reason::Eligible => { /* ship it */ }
    Reason::Overweight | Reason::UnsupportedLane | Reason::ServiceUnavailable => { /* refuse */ }
}
println!("decided by {} ({})", decision.revision, decision.revision_digest);
```

`Engine::open` loads every policy once and fails with every problem it found if any policy does not load. `Engine::open_with` and a reload interval pick up `bree activate` without a restart; see [Revisions](revisions.md#how-running-applications-notice). `Engine` is `Send + Sync`: open it once and share it, for example in an `Arc`.

`decide` validates the input and output against the contract, pins the contract version the bindings came from, and returns a `Decision`:

| Field | |
| --- | --- |
| `output` | The generated `Output` type |
| `policy` | The policy name |
| `contract_version` | The contract version the revision implements |
| `revision` | The revision that decided, such as `r1` |
| `revision_digest` | `sha256:` hash of that revision's code and contract |

Evaluation is synchronous and CPU-bound. In an async server, run it on a blocking thread (for example `tokio::task::spawn_blocking`) if your policies do enough work to matter. `shipment_eligibility` takes about 0.14 ms.

## Other entry points

| Method | Input | Output | Use it for |
| --- | --- | --- | --- |
| `decide::<C>(&C::Input)` | Generated type | `Decision<C::Output>` | Calls from your own code |
| `decide_value::<C>(serde_json::Value)` | Any JSON | `Decision<C::Output>` | Request bodies: the contract, not serde, decides what is valid, and reports every violation |
| `evaluate(policy, &Value)` | Any JSON | `Evaluation` with a JSON `output` | Policies you have no bindings for |
| `evaluate_request(&Request)` | A `Request` with an optional `revision` and `contract_version` | `Evaluation` | Evaluating a specific revision, as `bree check` and the HTTP API do |

`policies()` and `policy(name)` list what is loaded. `reload()` checks for changes on demand, and `last_reload_error()` says why the last reload was refused, if it was.

## Errors

Every method returns `bree::EvalError` on failure:

```rust
pub struct EvalError {
    pub code: ErrorCode,
    pub message: String,
    pub violations: Vec<Violation>, // for invalid_input and invalid_output
}
```

Match on `code`. A decision that says no, such as `Reason::Overweight`, is an `Ok`; an `Err` means no decision was made. See [the runtime](runtime.md#errors) for every code.
