# What each check guarantees

A Bree policy passes through several checks between the editor and a decision. Each one catches a different kind of mistake, and none catches everything. This page says what each guarantees, and what it does not, so you know which one to rely on for what.

| Layer | When | Catches | Does not catch |
| --- | --- | --- | --- |
| [Contract loading](#contract-loading) | `bree check`, and whenever policies load | Schemas outside the supported subset, and names no binding could use | Anything about the policy's code |
| [Generated files](#generated-files) | `bree check`, `bree gen --check`, `bree bindings --check` | Types that no longer match the schemas | Hand edits to generated files that still match |
| [Luau type checker](#the-luau-type-checker) | `bree check` | Wrong field names, wrong types, return values that do not fit the output contract | Constraints such as `minimum` or `pattern`, and wrong logic |
| [Fixtures](#fixtures) | `bree check` | Wrong decisions on the inputs you wrote down | Wrong decisions on inputs you did not |
| [Runtime validation](#runtime-validation) | Every evaluation | Any input or output that breaks the contract, and runaway policies | Valid but wrong decisions |
| [Rust compiler](#the-rust-compiler) | Building your application | Calling a policy with the wrong shape of data, unhandled reason codes | Values that break a constraint, such as a negative weight |
| [Go compiler](#the-go-compiler) | Building your application | Calling a policy with the wrong shape of data | Unknown enum values, values that break a constraint |

`bree check` runs the first four and exits with status 1 if any reports an error. Run it in CI on every change to the policy directory.

## Contract loading

Every schema is parsed against Bree's [subset of JSON Schema](contracts.md). A keyword outside the subset is an error with its location, not a warning and not ignored, because a constraint Bree silently skipped would be one nobody enforces.

**Guarantees:** every constraint in a contract is one Bree enforces at runtime, and every type in it can be generated for Luau, Rust and Go.

## Generated files

`bree check` regenerates each contract's `types.luau` in memory and compares it with the file on disk. `bree bindings --check` does the same for a Rust or Go bindings file.

**Guarantees:** the types the Luau checker and your compiler see are the ones the schemas describe.

## The Luau type checker

`bree check` runs `luau-analyze` 0.748, the official Luau checker, in strict mode on every revision. Besides checking the code as written, it checks that the entry module's function has the type `(Contract.Input) -> Contract.Output`, using the freshly generated types.

It catches mistakes like a misspelled field:

```text
error[types] shipment_eligibility@r1 policies/shipment_eligibility/revisions/r1/policy.luau:35: TypeError: Key 'weigth_grams' not found in table 'Input'
```

or a reason code the contract does not have, or a missing field in the returned table.

**Guarantees:** the policy reads only fields the input has, uses them as their types, and returns something shaped like the output.

**Does not guarantee:**

- **Constraints.** Luau types have no `minimum`, `maxLength` or `pattern`. A policy can return `{ eligible = true, reason = "eligible" }` with a constraint-breaking value in another field and type check.
- **Correct logic.** See the example below.
- **Soundness.** Luau's type system is gradual. An `any` passes everywhere, and some operations are typed more loosely than they behave: looking up a key in a `{ [string]: number }` table is typed as `number`, even when the key is missing and the result is `nil`. The engine still catches what follows at runtime, as a `policy_error` or `invalid_output`.

## Fixtures

Every fixture of every revision is evaluated through the real engine, with input and output validation, and its result compared with the expected output or error code.

**Guarantees:** on each input you wrote a fixture for, the revision makes exactly the decision you wrote down.

**Does not guarantee:** anything about other inputs. Fixtures are as good as the cases you choose. Write one for each reason code, each boundary (exactly at a limit, one over), and each kind of malformed input you care about.

### Typed, but wrong

[`examples/typed-but-wrong`](../examples/typed-but-wrong) is `shipment_eligibility` with one comparison changed:

```diff
-	if input.weight_grams > limit.max_weight_grams then
+	if input.weight_grams >= limit.max_weight_grams then
```

Comparing two integers is well typed, so the Luau checker passes it. The `at_weight_limit` fixture does not, because a 30,000 g parcel on a 30,000 g service should still ship:

```console
$ bree --policies examples/typed-but-wrong/policies check
error[fixture] shipment_eligibility@r1 examples/typed-but-wrong/policies/shipment_eligibility/revisions/r1/fixtures/at_weight_limit.json: fixture `at_weight_limit`: expected output {"eligible":true,"reason":"eligible"} but the policy returned {"eligible":false,"reason":"overweight"}
checked 1 policy, 1 revision: 5 fixtures passed, 1 failed; types: luau-analyze (...)
FAILED: 1 error
```

Types tell you the policy returns a valid `Output`. Only fixtures tell you it returns the right one. `crates/bree/tests/typed_but_wrong.rs` keeps this example failing in exactly this way.

## Runtime validation

Every evaluation validates the input before the policy runs and the output after, against the full contract, constraints included. This happens in the engine itself, so it is the same for `bree run`, the Rust API, Laravel Rust and the HTTP API. Execution and memory limits are enforced on the same path.

**Guarantees:**

- A policy never sees input that breaks its contract. The caller gets `invalid_input` with every violation listed.
- A caller never gets output that breaks the contract. A policy that returns one fails with `invalid_output`.
- A policy cannot run forever or use unbounded memory.

**Does not guarantee:** that a valid decision is the right one. That is what fixtures are for.

See [the runtime](runtime.md) for the error codes and limits.

## The Rust compiler

`bree bindings --lang rust` generates serde types and a `Contract` marker for each contract version. [`Engine::decide`](rust.md) takes the generated `Input` and returns the generated `Output`.

**Guarantees:**

- You cannot call a policy with a missing field, a misspelled one, or the wrong type, because it would not compile.
- Reason codes are Rust enums, so a `match` that misses one does not compile.
- The call pins the contract version the bindings came from. If the active revision implements another version, the call fails with `contract_mismatch` instead of mis-reading the output.

**Does not guarantee:** constraints. `weight_grams: -5` compiles; the engine rejects it with `invalid_input`.

## The Go compiler

`bree bindings --lang go` generates Go structs, and a string type with constants for each enum. The Go client that evaluates policies with them is not available yet.

**Guarantees:** you cannot build a struct with a missing field name or the wrong field type.

**Does not guarantee:** enum values or constraints. Go string types accept any string, so `contract.Service("drone")` compiles, and the engine rejects it with `invalid_input`. A Go `switch` over reason codes is not checked for exhaustiveness.
