<h1 align="center">Bree</h1>

<h3 align="center">Business rules in Luau, checked against typed contracts, and evaluated inside your Rust application.</h3>

<p align="center">
  <a href="docs/getting-started.md"><b>Getting started</b></a> ·
  <a href="docs/laravel-rust.md"><b>Laravel Rust</b></a> ·
  <a href="docs/guarantees.md"><b>Guarantees</b></a> ·
  <a href="CONTRIBUTING.md"><b>Contributing</b></a>
</p>

<br>

```lua
--!strict
local Contract = require("../../contracts/v1/types")

local THRESHOLD_CENTS = { CA = 7500, US = 5000 }

return function(input: Contract.Input): Contract.Output
	return { free = input.order_total_cents >= THRESHOLD_CENTS[input.country] }
end
```

```console
$ bree check
checked 1 policy, 1 revision: 2 fixtures passed, 0 failed; types: luau-analyze (.tools/luau-0.748/luau-analyze)
ok

$ echo '{"order_total_cents": 8000, "country": "CA"}' | bree run free_shipping
{
  "policy": "free_shipping",
  "contract_version": 1,
  "revision": "r1",
  "revision_digest": "sha256:fa3faf17c84057b67889b6f1e5a77bfd857cab77067c8ce7fd1dcf7d18b23a88",
  "output": {
    "free": true
  }
}
```

<p align="center"><sub>The policy from <a href="docs/getting-started.md#write-a-policy">Getting started</a>. Its contract and fixtures are in <a href="examples/getting-started/policies/free_shipping">examples/getting-started</a>.</sub></p>

## What is Bree?

Bree keeps the rules that change often (eligibility, limits, pricing tiers, approvals) out of your application code. You write each rule as a small Luau function with a JSON Schema contract for its input and output. `bree check` type checks the function against the contract and runs its fixtures, and your application calls it through generated types.

The engine is a Rust library. Rust and [Laravel Rust](docs/laravel-rust.md) applications embed it and evaluate in-process; other languages can use the [HTTP API](docs/http-api.md). A Go client that embeds the same engine is in progress and not ready yet. Bree decides; it does not store data, fetch it, or act on a decision.

<table>
<tr>
<td width="50%" valign="middle">

### One contract, checked on both sides

The contract generates Luau types for the policy and Rust types for your application, so a misspelled field fails `bree check` on one side and `cargo build` on the other. At runtime, every input and output is validated against the full contract, constraints included.

[Contracts →](docs/contracts.md)

</td>
<td width="50%">

```text
error[types] shipment_eligibility@r1 policies/shipment_eligibility/revisions/r1/policy.luau:35: TypeError: Key 'weigth_grams' not found in table 'Input'
```

```rust
let decision = bree.decide::<Contract>(&Input {
    weight_grams: 2_500,
    service: Service::Standard,
    // ...
})?;
match decision.output.reason {
    Reason::Eligible => ship(),
    _ => refuse(),
}
```

</td>
</tr>
<tr>
<td width="50%">

```rust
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

</td>
<td width="50%" valign="middle">

### In your process, not across a network

`bree-laravel` registers the engine as a Laravel Rust service. A decision takes about 0.14 ms in the same process as the request, sandboxed, with step, memory and time limits, and with no Bree server to deploy.

[Laravel Rust →](docs/laravel-rust.md)

</td>
</tr>
<tr>
<td width="50%" valign="middle">

### Change a rule without a rebuild

Add a revision, check it, activate it. Running applications pick it up within a second, and every decision names the revision and digest that made it. Rolling back is activating the old one.

[Revisions →](docs/revisions.md)

</td>
<td width="50%">

```console
$ bree activate shipment_eligibility r2
shipment_eligibility: r1 -> r2 (sha256:1c7a21be...)

$ curl -X POST localhost:8000/api/shipments/eligibility -d '...'
{"eligible":false,"reason":"overweight","revision":"r2"}
```

</td>
</tr>
</table>

## Features

<table>
<tr>
<td width="33%" valign="top">

**Policies**
- Luau functions, one directory per policy
- Split into modules with relative `require`
- Explicit revisions, each with its own fixtures
- A `sha256` digest for every revision

</td>
<td width="33%" valign="top">

**Contracts**
- JSON Schema 2020-12, a documented subset
- Unsupported keywords rejected, never ignored
- Generated Luau types for policies
- Generated Rust and Go types for callers

</td>
<td width="33%" valign="top">

**Checking**
- `bree check` exits non-zero on any error
- Strict Luau type checking with `luau-analyze`
- Stale generated files detected
- Every fixture of every revision run

</td>
</tr>
<tr>
<td width="33%" valign="top">

**Runtime**
- Input and output validated on every call
- No clock, files, network or randomness
- Step, memory and time limits per policy
- Stable error codes with JSON Pointer violations

</td>
<td width="33%" valign="top">

**Revisions**
- `bree activate` checks before it switches
- Picked up by running apps without a restart
- A bad reload keeps the last good policies
- Contract changes refused unless allowed

</td>
<td width="33%" valign="top">

**Integrations**
- Embedded Rust API with typed `decide`
- Laravel Rust service provider
- HTTP API for other languages
- Go client: in progress

</td>
</tr>
</table>

## Built with

<p>
  <img src="https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/Luau-00A2FF?style=for-the-badge&logo=lua&logoColor=white" alt="Luau">
  <img src="https://img.shields.io/badge/JSON_Schema-000000?style=for-the-badge&logo=json&logoColor=white" alt="JSON Schema">
</p>

## Quick start

Requires Rust 1.99+, a C++ compiler, and `bash`, `curl` and `unzip`.

```bash
git clone https://github.com/breeso/bree && cd bree
cargo install --path crates/bree-cli
export BREE_LUAU_ANALYZE="$(bash scripts/install-luau.sh)"
bree check
```

Then [write your first policy](docs/getting-started.md#write-a-policy), or [run the Laravel Rust example](docs/laravel-rust.md#run-the-example).

## Learn more

| | |
|---|---|
| **Start** | [Getting started](docs/getting-started.md) · [The bree command](docs/cli.md) |
| **Writing policies** | [Policies](docs/policies.md) · [Contracts](docs/contracts.md) · [The runtime](docs/runtime.md) |
| **Shipping** | [Revisions](docs/revisions.md) · [What each check guarantees](docs/guarantees.md) |
| **Calling Bree** | [Rust](docs/rust.md) · [Laravel Rust](docs/laravel-rust.md) · [HTTP API](docs/http-api.md) |

## License

Bree is open-source software licensed under the [MIT license](LICENSE).
