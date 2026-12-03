<h1 align="center">Bree</h1>

<h3 align="center">Business rules in Luau, type checked and tested when your Rust or Go application builds.</h3>

<p align="center">
  <a href="docs/getting-started.md"><b>Getting started</b></a> ·
  <a href="docs/rules.md"><b>Writing rules</b></a> ·
  <a href="docs/guarantees.md"><b>Guarantees</b></a> ·
  <a href="https://github.com/breeso/bree-go"><b>Go</b></a> ·
  <a href="CONTRIBUTING.md"><b>Contributing</b></a>
</p>

<br>

```lua
--!strict
-- rules/free_shipping.luau

export type Input = {
	-- The order total before tax, in cents.
	order_total_cents: int,
	country: "CA" | "US",
}

export type Output = {
	free: boolean,
}

local THRESHOLD_CENTS = { CA = 7500, US = 5000 }

return function(input: Input): Output
	if input.order_total_cents < 0 then
		invalid("order_total_cents", "must not be negative")
	end
	return { free = input.order_total_cents >= THRESHOLD_CENTS[input.country] }
end
```

```rust
mod rules {
    bree::rules!("rules");
}
use rules::free_shipping::{self, Country, Input};

let engine = bree::Engine::embedded(&rules::RULES)?;
let decision = free_shipping::decide(&engine, &Input { order_total_cents: 8_000, country: Country::Ca })?;
assert!(decision.output.free);
```

<p align="center"><sub>The rule <code>bree init</code> writes, called from Rust with the types generated from it. <a href="docs/getting-started.md">Getting started</a> walks through it.</sub></p>

## What is Bree?

Bree keeps the rules that change often (eligibility, limits, pricing tiers, approvals) out of your application code and in small Luau files next to it. Each rule declares its `Input` and `Output` types and has its tests in a file beside it. When your application builds, Bree type checks every rule, runs every test, and generates Rust or Go types from the Luau, so a broken rule fails the build the same way broken code does.

Rules evaluate in your own process, in a sandbox, in about 0.14 ms. There is no server to run. Git is the history: a rule changes the way code does, through a commit and a review. Bree decides; it does not store data, fetch it, or act on a decision.

<table>
<tr>
<td width="50%" valign="middle">

### A wrong rule does not compile

`bree::rules!` checks the rules while your crate compiles. A misspelled field, an output of the wrong shape, or a failing test is a compile error that names the file and line. Rust code that uses a field the rule no longer has fails too, because its types come from the rule.

[What each check guarantees →](docs/guarantees.md)

</td>
<td width="50%">

```text
error: rules/free_shipping.luau:22: Key 'order_totl_cents' not found in table 'Input'
 --> src\main.rs:2:5
  |
2 |     bree::rules!("rules");
  |     ^^^^^^^^^^^^^^^^^^^^^
```

```text
error[E0560]: struct `Input` has no field named `order_total`
  --> src\main.rs:11:9
   |
11 |         order_total: 8_000,
   |         ^^^^^^^^^^^ `Input` does not have this field
```

</td>
</tr>
<tr>
<td width="50%">

```lua
-- rules/free_shipping.test.luau, line 4
test("US orders ship free from $50", function()
	expect(free_shipping({ order_total_cents = 5000, country = "US" })).toEqual({ free = true })
end)
```

```text
error: rules/free_shipping.test.luau:5: test "US orders ship free from $50" failed
           expected { free = true }
                got { free = false }
```

</td>
<td width="50%" valign="middle">

### Tests live next to the rule

A rule that type checks can still be wrong. Its tests, in `free_shipping.test.luau`, run with `bree check`, with `cargo build`, with `go generate`, and every time an application loads the rules. Tests are type checked too, so a test cannot expect a value the rule could never return.

[Tests →](docs/testing.md)

</td>
</tr>
<tr>
<td width="50%" valign="middle">

### In your process, for Rust and Go

Rust applications embed the engine as a crate, with a service provider for [Laravel Rust](docs/laravel-rust.md). Go applications link the same engine through cgo with [bree-go](https://github.com/breeso/bree-go), with a package for Laravel Go. Every call checks its input and output against the rule's types and runs under step, memory and time limits.

[The runtime →](docs/runtime.md)

</td>
<td width="50%">

```go
d, err := rules.ShipmentEligibility.Decide(engine, rules.ShipmentEligibilityInput{
	WeightGrams: 2500,
	Service:     rules.ShipmentEligibilityServiceStandard,
	// ...
})
if err != nil {
	return breelaravel.Fail(err) // invalid() becomes a 422 naming the field
}
```

</td>
</tr>
</table>

## Features

<table>
<tr>
<td width="33%" valign="top">

**Rules**
- One Luau file per rule, folders for groups
- Shared modules with relative `require`
- `invalid(field, message)` to reject input
- Comments become docs in generated code

</td>
<td width="33%" valign="top">

**Types**
- Strict Luau type checking, in-process
- Rust structs and enums from `Input` and `Output`
- Go types from the same rules with `bree-gen`
- A fingerprint ties built code to the rule's types

</td>
<td width="33%" valign="top">

**Tests**
- `test` and `expect` in `*.test.luau`
- Run on check, on build and on every load
- Type checked like the rules they test
- Failures show expected and actual values

</td>
</tr>
<tr>
<td width="33%" valign="top">

**Runtime**
- A fresh sandboxed VM per evaluation
- No files, network, clock or randomness
- Input and output validated on every call
- Step, memory and time limits

</td>
<td width="33%" valign="top">

**Reloading (optional)**
- Load rules from a directory instead of the binary
- A change is used only if it checks and passes
- A refused change keeps the last good rules
- Every reload, or refusal, reported to a hook

</td>
<td width="33%" valign="top">

**Integrations**
- Rust crate with typed `decide`
- Laravel Rust service provider
- Go and Laravel Go through cgo, no server
- `bree serve` HTTP API for anything else

</td>
</tr>
</table>

## Built with

<p>
  <img src="https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/Luau-00A2FF?style=for-the-badge&logo=lua&logoColor=white" alt="Luau">
  <img src="https://img.shields.io/badge/Go-00ADD8?style=for-the-badge&logo=go&logoColor=white" alt="Go">
</p>

## Quick start

Requires Rust 1.99+ and a C++ compiler.

```bash
cargo install --git https://github.com/breeso/bree bree-cli
bree init
bree check
echo '{"order_total_cents": 8000, "country": "CA"}' | bree run free_shipping
```

Then [call the rule from Rust](docs/getting-started.md#call-it-from-rust), or from Go with [bree-go](https://github.com/breeso/bree-go).

## Learn more

| | |
|---|---|
| **Start** | [Getting started](docs/getting-started.md) · [Editor setup](docs/editors.md) · [The bree command](docs/cli.md) |
| **Writing rules** | [Rules and types](docs/rules.md) · [Tests](docs/testing.md) · [What each check guarantees](docs/guarantees.md) |
| **Running rules** | [The runtime](docs/runtime.md) · [Reloading](docs/reloading.md) |
| **Calling Bree** | [Rust](docs/rust.md) · [Laravel Rust](docs/laravel-rust.md) · [Go and Laravel Go](https://github.com/breeso/bree-go) · [HTTP API](docs/http-api.md) |

## License

Bree is open-source software licensed under the [MIT license](LICENSE).
