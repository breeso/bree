# Laravel Rust

`bree-laravel` adds Bree to a [Laravel Rust](https://crates.io/crates/laravel-rust) application. Policies run inside the application process, in the same engine as `bree check`, so there is no Bree server to deploy and no network hop on the request path.

It works with `laravel-rust` 0.1.4 and later 0.1 releases. This repository builds and tests against 0.1.5.

## Run the example

[`examples/laravel-rust`](../examples/laravel-rust) is a Laravel Rust application with one route, `POST /api/shipments/eligibility`, that asks the `shipment_eligibility` policy whether a parcel can ship.

Requires Rust 1.99+ and a C++ compiler. From the repository root:

```bash
cd examples/laravel-rust
cp .env.example .env
cargo run -- key:generate
cargo run
```

The application listens on `http://127.0.0.1:8000` and reads the repository's `policies/` directory. In another terminal:

```console
$ curl -s -X POST http://127.0.0.1:8000/api/shipments/eligibility \
    -H 'Content-Type: application/json' \
    -d '{"origin_postal_prefix":"M5V","destination_postal_prefix":"H2X","weight_grams":22000,"service":"express","service_limits":[{"service":"express","max_weight_grams":30000,"origin_prefixes":["M"],"destination_prefixes":["H","M"]}]}'
{"eligible":true,"reason":"eligible","revision":"r1"}
```

Input that breaks the contract gets Bree's `invalid_input` error with status 422, listing every problem:

```console
$ curl -s -X POST http://127.0.0.1:8000/api/shipments/eligibility \
    -H 'Content-Type: application/json' \
    -d '{"origin_postal_prefix":"m5v","destination_postal_prefix":"H2X","weight_grams":0,"service":"drone","service_limits":[]}'
{"error":{"code":"invalid_input","message":"the input does not match the shipment_eligibility contract, version 1","violations":[{"path":"/origin_postal_prefix","message":"must match the pattern ^[A-Z0-9]{1,5}$"},{"path":"/weight_grams","message":"must be at least 1"},{"path":"/service","message":"must be one of: standard, express, overnight"}]}}
```

Now change the rule while the application keeps running. From the repository root, in the second terminal:

```console
$ bree activate shipment_eligibility r2
shipment_eligibility: r1 -> r2 (sha256:1c7a21be4031bad7e6f0dcc3005034d448b53860fe200eaa1303b2784e507bc9)
```

Send the first request again. Within a second, with no rebuild or restart, the answer changes and names the new revision:

```json
{"eligible":false,"reason":"overweight","revision":"r2"}
```

Run `bree activate shipment_eligibility r1` to put it back.

The example's tests run the policy's fixtures through the generated bindings: `cargo test -p bree-example-laravel-rust`.

## Add Bree to your application

### 1. Dependencies

```toml
[dependencies]
bree = { git = "https://github.com/breeso/bree" }
bree-laravel = { git = "https://github.com/breeso/bree" }
```

While the repository is private, fetch it with your Git credentials: set `CARGO_NET_GIT_FETCH_WITH_CLI=true`, or `git-fetch-with-cli = true` under `[net]` in `.cargo/config.toml`.

### 2. Register the provider

In `src/app.rs`:

```rust
pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(bree_laravel::BreeServiceProvider);
        })
        // ...
}
```

The provider registers a `Bree` singleton and loads the policies while the application boots. If they do not load, the application does not start, so a broken policy directory never serves requests.

### 3. Configure it

| Variable | Default | |
| --- | --- | --- |
| `BREE_POLICIES` | `policies` | The policy directory, relative to where the application runs |
| `BREE_RELOAD_INTERVAL_MS` | `1000` | How often to look for policy changes. `0` loads once at startup |

### 4. Generate bindings

```bash
bree bindings --policy shipment_eligibility --lang rust --out src/shipment_eligibility.rs
```

and declare the module in `src/lib.rs`: `pub mod shipment_eligibility;`.

### 5. Use it in a handler

Take `Inject<Bree>`. For a request body, `decide_value` lets the contract validate the raw JSON, so a client gets Bree's error with every violation rather than the first serde error:

```rust
use bree_laravel::{Bree, error_response};
use laravel::prelude::*;
use serde::Serialize;

use crate::shipment_eligibility::{Contract, Reason};

#[derive(Serialize)]
pub struct Eligibility {
    pub eligible: bool,
    pub reason: Reason,
    pub revision: String,
}

pub async fn eligibility(bree: Inject<Bree>, request: Request) -> laravel::Result<Response> {
    let input: serde_json::Value = request.json()?;
    Ok(match bree.decide_value::<Contract>(input) {
        Ok(decision) => Json(Eligibility {
            eligible: decision.output.eligible,
            reason: decision.output.reason,
            revision: decision.revision,
        })
        .into_response(),
        Err(error) => error_response(&error),
    })
}
```

and route it in `src/routes/api.rs`:

```rust
route.post("/shipments/eligibility", shipments::eligibility);
```

When your code builds the input itself, use the typed `bree.decide::<Contract>(&input)` instead. See [the Rust API](rust.md).

`error_response` renders an error the way the [HTTP API](http-api.md) does: `{"error": {"code", "message", "violations"}}` with the code's status, such as 422 for `invalid_input`. A body that is not JSON at all never reaches Bree: `request.json()` fails first, and Laravel answers with its own 400 response.

## Deploying

Ship the policy directory with the application, or put it where `BREE_POLICIES` points on the server. Activating a revision there takes effect in running applications within the reload interval. See [Revisions](revisions.md#distributing-policies).
