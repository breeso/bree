# bree-rules

Business rules in Luau, type checked and tested when your Rust application compiles.

```toml
[dependencies]
bree-rules = "0.1"
```

The package is `bree-rules`; the library is `bree`, so code writes `bree::…`. (The name `bree` on crates.io belongs to an unrelated crate.)

A rule is a Luau file with its own `Input` and `Output` types, and its tests sit beside it:

```lua
--!strict
-- rules/free_shipping.luau
export type Country = "CA" | "US"

export type Input = {
	-- The order total before tax, in cents.
	order_total_cents: int,
	country: Country,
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

`bree::rules!` type checks every rule and test in the directory and runs the tests while your crate compiles, then generates Rust types from the rules:

```rust
mod rules {
    bree::rules!("rules");
}

use rules::free_shipping::{self, Country, Input};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let engine = bree::Engine::embedded(&rules::RULES)?;

    let decision = free_shipping::decide(&engine, &Input {
        order_total_cents: 8_000,
        country: Country::Ca,
    })?;

    println!("free shipping: {}", decision.output.free);
    Ok(())
}
```

A typo in a rule, an output of the wrong shape, or a failing test is a compile error naming the file and line. Rust code that uses a field the rule does not have fails to compile too. Each decision runs in a fresh sandbox, in about 0.14 ms, with no server.

Requires Rust 1.99 or newer and a C++ compiler: the Luau VM and type checker build from source.

- [Getting started](https://bree.so/docs/getting-started/)
- [Rust](https://bree.so/docs/rust/): everything the macro generates, and the engine API
- [Rules and types](https://bree.so/docs/rules/) and [tests](https://bree.so/docs/testing/)
- [`bree-cli`](https://crates.io/crates/bree-cli): `bree init`, `bree check` and `bree run` from a terminal

MIT licensed. Source: [github.com/breeso/bree](https://github.com/breeso/bree).
