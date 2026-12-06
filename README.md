<h1 align="center">Bree</h1>

<h3 align="center">Business rules in Luau, type checked and tested when your Rust or Go application builds.</h3>

<p align="center">
  <a href="https://bree.so"><b>bree.so</b></a> ·
  <a href="docs/getting-started.md"><b>Getting started</b></a> ·
  <a href="docs/rules.md"><b>Writing rules</b></a> ·
  <a href="https://github.com/breeso/bree-go"><b>Go</b></a>
</p>

<p align="center">
  <a href="https://github.com/breeso/bree/actions/workflows/ci.yml"><img src="https://github.com/breeso/bree/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>

A rule is a Luau file with its own `Input` and `Output` types:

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

Its tests sit beside it in `free_shipping.test.luau`. Your application calls it with types generated from the rule:

```rust
mod rules {
    bree::rules!("rules"); // type checks the rules and runs their tests, at compile time
}
use rules::free_shipping::{self, Country, Input};

let engine = bree::Engine::embedded(&rules::RULES)?;
let decision = free_shipping::decide(&engine, &Input { order_total_cents: 8_000, country: Country::Ca })?;
assert!(decision.output.free);
```

If the rule has a typo, returns the wrong shape, or fails a test, `cargo build` fails and names the file and line. Go gets the same from `go generate`.

## Try it

Requires Rust 1.99+ and a C++ compiler. The first install builds Luau from source and takes a few minutes.

```bash
cargo install bree-cli
bree init     # writes an example rule, its tests, and editor types to rules/
bree check    # type checks the rules and runs the tests
echo '{"order_total_cents": 8000, "country": "CA"}' | bree run free_shipping
```

```console
$ bree check
ok   free_shipping  3 tests passed

1 rule, 3 tests passed
```

Now change `>=` to `>` in `rules/free_shipping.luau` and run `bree check` again:

```text
rules/free_shipping.test.luau:5: test "US orders ship free from $50" failed
    expected { free = true }
         got { free = false }

FAIL free_shipping  1 of 3 tests failed

1 rule: 2 tests passed, 1 failed
```

## Use it in your application

| Your application | Start here |
| --- | --- |
| Rust | `cargo add bree-rules`, then [Getting started](docs/getting-started.md#call-it-from-rust) and [Rust](docs/rust.md) |
| Laravel Rust | [Laravel Rust](docs/laravel-rust.md): a service provider and an example app |
| Go | [bree-go](https://github.com/breeso/bree-go): `go generate` checks the rules and writes Go types |
| Laravel Go | [Laravel Go](https://github.com/breeso/bree-go/blob/main/docs/laravel-go.md): a package and an example app |
| Anything else | [`bree serve`](docs/http-api.md): the same engine over HTTP |

Rust and Go run the engine inside your process, with no server and no network hop: a decision takes about 0.14 ms.

## How it works

- **Types.** Bree type checks every rule and test with Luau's own type checker in strict mode, and generates Rust structs and enums, or Go types, from each rule's `Input` and `Output`. Code that uses a field the rule does not have does not compile.
- **Tests.** `test` and `expect` in `*.test.luau`. They run with `bree check`, `cargo build`, `go generate`, and every time an application loads the rules.
- **Constraints.** `invalid(field, message)` rejects input the types allow but the business does not. Callers get a 422-style error naming the field.
- **Runtime.** Each call runs in a fresh sandbox with no files, network, clock or randomness, under step, memory and time limits. Input and output are checked against the rule's types on every call.
- **History.** Rules are files in your repository, so Git is their history and review is a pull request. Every decision carries a digest of the exact source that made it, and the fingerprint of the types it was made under.
- **Reloading (optional).** An application can watch a rules directory. A change is used only once it type checks and its tests pass; otherwise the last good rules stay.

[What each check guarantees](docs/guarantees.md), and what it does not.

## Documentation

| | |
| --- | --- |
| Start | [Getting started](docs/getting-started.md) · [Editor setup](docs/editors.md) · [The bree command](docs/cli.md) |
| Writing rules | [Rules and types](docs/rules.md) · [Tests](docs/testing.md) · [Guarantees](docs/guarantees.md) |
| Running rules | [The runtime](docs/runtime.md) · [Reloading](docs/reloading.md) · [Shipping rule changes](docs/shipping-rule-changes.md) |
| Calling Bree | [Rust](docs/rust.md) · [Laravel Rust](docs/laravel-rust.md) · [Go and Laravel Go](https://github.com/breeso/bree-go) · [HTTP API](docs/http-api.md) |

The same pages are at [bree.so/docs](https://bree.so/docs/).

## Status

Bree is at 0.1, on crates.io as [`bree-rules`](https://crates.io/crates/bree-rules) (the name `bree` belongs to an unrelated crate; the library is still `bree`) and [`bree-cli`](https://crates.io/crates/bree-cli). Go support runs on Linux (amd64 and arm64) and builds the engine library from source. Expect breaking changes before 1.0; they will be listed in the release notes.

## Contributing

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers the layout, the checks CI runs, and how the docs are kept accurate. Report security issues privately, as described in [SECURITY.md](SECURITY.md).

## License

Bree is open-source software licensed under the [MIT license](LICENSE).
