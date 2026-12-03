# Getting started

This guide installs the `bree` command from source, checks the policies in this repository, and walks through writing a new policy from an empty directory.

Bree is not published to crates.io yet, so everything here builds from a checkout.

## Requirements

- Rust 1.99 or later.
- A C++ compiler. Bree embeds the Luau VM, which Cargo compiles from source: the Visual Studio Build Tools on Windows, or GCC or Clang on Linux and macOS.
- `bash`, `curl` and `unzip` for the Luau checker install script. On Windows, use Git Bash.

## Install

```bash
git clone https://github.com/breeso/bree
cd bree
cargo install --path crates/bree-cli
```

This puts `bree` in `~/.cargo/bin`. Check it with `bree --version`.

`bree check` type checks policies with `luau-analyze`, the official Luau checker. Bree is pinned to Luau 0.748, and the install script downloads that release, verifies its checksum, and prints the path to the checker:

```bash
export BREE_LUAU_ANALYZE="$(bash scripts/install-luau.sh)"
```

The checker lands in `.tools/luau-0.748/`, which Git ignores. You can also pass `--luau-analyze <path>` to `bree check`, or put `luau-analyze` on your `PATH`.

## Check the example policies

From the repository root:

```console
$ bree check
checked 2 policies, 3 revisions: 16 fixtures passed, 0 failed; types: luau-analyze (.tools/luau-0.748/luau-analyze)
ok
```

`bree check` exits with status 1 on any error, so you can run it in CI as it is. [What each check guarantees](guarantees.md) explains the stages.

## Evaluate a decision

`bree run` evaluates a policy once. It reads the input from a file with `--input <file>`, or from standard input:

```console
$ echo '{"origin_postal_prefix":"M5V","destination_postal_prefix":"H2X","weight_grams":2500,"service":"standard","service_limits":[{"service":"standard","max_weight_grams":30000,"origin_prefixes":["M","K"],"destination_prefixes":["H","M","K"]}]}' | bree run shipment_eligibility
{
  "policy": "shipment_eligibility",
  "contract_version": 1,
  "revision": "r1",
  "revision_digest": "sha256:f68b32a9ef47dc9410297280db90ab5ffe7543f61038d62891442716fb671e71",
  "output": {
    "eligible": true,
    "reason": "eligible"
  }
}
```

Every decision names the revision that made it and a digest of that revision's code and contract. `bree run` exits with 0 when the policy made a decision and 2 when evaluation failed, with the error as JSON on standard output.

## Write a policy

This section builds a `free_shipping` policy in a new directory. The finished policy is in [`examples/getting-started`](../examples/getting-started/policies/free_shipping). Run it anywhere; `bree` looks for a `policies/` directory in the current directory, or wherever `--policies` or `BREE_POLICIES` points.

### 1. Describe the policy

```bash
mkdir -p policies/free_shipping/contracts/v1 policies/free_shipping/revisions/r1/fixtures
```

`policies/free_shipping/policy.json` names the revision that is live:

```json
{ "active_revision": "r1" }
```

### 2. Write the contract

A contract is a pair of JSON Schemas: what the policy receives and what it must return. Bree accepts a [subset of JSON Schema](contracts.md) and rejects anything outside it.

`policies/free_shipping/contracts/v1/input.schema.json`:

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "additionalProperties": false,
  "required": ["order_total_cents", "country"],
  "properties": {
    "order_total_cents": { "type": "integer", "minimum": 0 },
    "country": { "title": "Country", "type": "string", "enum": ["CA", "US"] }
  }
}
```

`policies/free_shipping/contracts/v1/output.schema.json`:

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "additionalProperties": false,
  "required": ["free"],
  "properties": {
    "free": { "type": "boolean" }
  }
}
```

### 3. Generate the Luau types

```console
$ bree gen
wrote policies/free_shipping/contracts/v1/types.luau
```

The generated module holds one Luau type per object and enum in the contract:

```lua
export type Country = "CA" | "US"

export type Input = {
	order_total_cents: number,
	country: Country,
}

export type Output = {
	free: boolean,
}
```

Commit it. `bree check` fails if it falls out of date with the schemas.

### 4. Write the revision

`policies/free_shipping/revisions/r1/revision.json` says which contract version the revision implements:

```json
{ "contract": 1 }
```

`policies/free_shipping/revisions/r1/policy.luau` returns the function Bree calls:

```lua
--!strict
local Contract = require("../../contracts/v1/types")

local THRESHOLD_CENTS = { CA = 7500, US = 5000 }

return function(input: Contract.Input): Contract.Output
	return { free = input.order_total_cents >= THRESHOLD_CENTS[input.country] }
end
```

### 5. Add fixtures

A fixture is an input and the decision you expect. `fixtures/us_over_threshold.json`:

```json
{
  "input": { "order_total_cents": 5000, "country": "US" },
  "expect": { "output": { "free": true } }
}
```

`fixtures/ca_under_threshold.json`:

```json
{
  "input": { "order_total_cents": 5000, "country": "CA" },
  "expect": { "output": { "free": false } }
}
```

### 6. Check and run it

```console
$ bree check
checked 1 policy, 1 revision: 2 fixtures passed, 0 failed; types: luau-analyze (...)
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

## Next

- [Laravel Rust](laravel-rust.md): evaluate policies inside a Laravel Rust application.
- [Revisions](revisions.md): ship a change without rebuilding the applications that use it.
- [Policies](policies.md): the directory layout, modules and fixtures in full.
