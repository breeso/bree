# The runtime

Every way of evaluating a policy (`bree run`, `bree check`, the Rust API, Laravel Rust and `bree serve`) goes through one engine, in `crates/bree`. This page describes what that engine lets a policy do, how it limits it, and how it reports failure.

## One evaluation

1. Validate the input against the contract's `input.schema.json`. If it fails, the policy never runs.
2. Start a fresh, sandboxed Luau VM. Nothing carries over from one evaluation to the next.
3. Load the revision's entry module from bytecode compiled when the policy loaded, and call the function it returns with the input.
4. Convert the returned table to JSON, guided by the output contract, and validate it against `output.schema.json`.
5. Return the output with the policy name, contract version, revision id and revision digest.

On this repository's `shipment_eligibility` policy, that takes about 0.14 ms at the median and 0.3 ms at the 99th percentile on a desktop machine. Measure your own with:

```bash
cargo run --release -p bree --example latency -- policies
```

## What a policy can use

Policies get Luau's `table`, `string`, `math`, `utf8`, `bit32` and `buffer` libraries, and the basic functions such as `pairs`, `ipairs`, `type`, `tostring`, `tonumber`, `select`, `error`, `pcall` and `assert`.

They do not get:

| Removed | Why |
| --- | --- |
| `os`, `io` | No clock, files, processes or environment variables |
| `math.random`, `math.randomseed` | The same input must always give the same decision |
| `print` | Nowhere to print to; return what you want to know |
| `debug`, `getfenv`, `setfenv`, `loadstring`, `newproxy`, `collectgarbage`, `gcinfo` | No way around the sandbox or into the VM |

There is no network access, and `require` loads only the revision's own modules and its contract types (see [Modules](policies.md#modules)). The VM also runs in Luau's sandbox mode, which makes the built-in libraries and globals read-only.

### Determinism

A decision depends only on the input and the revision. Anything else the decision needs comes in as input:

- **Time.** Pass `now` as a field, such as an ISO 8601 string or a Unix timestamp, rather than reading a clock.
- **External data.** Pass the data the decision is about. `shipment_eligibility` receives the carrier's `service_limits` in the request instead of fetching them, so a fixture can pin them down and a decision can be replayed later from its input.

Same input, same revision, same output. That is what makes fixtures meaningful and decisions reproducible.

## Limits

Each policy has three limits, set in its `policy.json` (see [policy.json](policies.md#policyjson) for the defaults):

| Limit | What it counts | Error |
| --- | --- | --- |
| `max_steps` | Luau interrupt checks, which happen about once per loop iteration and function call | `execution_limit_exceeded` |
| `timeout_ms` | Wall-clock time, checked every 1,024 steps | `execution_limit_exceeded` |
| `max_memory_bytes` | Memory the VM allocates, including the input | `memory_limit_exceeded` |

A policy that hits a limit stops at once and the caller gets the error. The `runaway` policy in this repository exists to prove that: one input loops forever and one allocates forever, and its fixtures expect both errors.

One gap to know about: time is checked between steps, so time spent inside a single library call, such as one `string.rep` or `string.find` on a very large string, is not interrupted until the call returns. The memory limit still applies inside the call.

## Errors

A decision is a successful evaluation, even when the decision is "no". `{"eligible": false, "reason": "overweight"}` is a normal output. Errors are for everything else, and each has a stable code:

| Code | HTTP status | Meaning |
| --- | --- | --- |
| `invalid_request` | 400 | The request itself is malformed: not JSON, no `input`, or an unknown field in an HTTP request body. |
| `invalid_input` | 422 | The input does not match the input contract. Comes with `violations`. |
| `policy_not_found` | 404 | No policy by that name is loaded. |
| `revision_not_found` | 404 | The policy has no revision by that id. |
| `contract_mismatch` | 409 | The caller pinned a contract version the revision does not implement. |
| `invalid_output` | 500 | The policy returned something the output contract does not allow. Comes with `violations`. |
| `policy_error` | 500 | The policy raised an error, such as indexing `nil`, or did not return a function. |
| `execution_limit_exceeded` | 500 | The policy ran past `max_steps` or `timeout_ms`. |
| `memory_limit_exceeded` | 500 | The policy tried to allocate past `max_memory_bytes`. |

`violations` is a list of `{ "path", "message" }`, where `path` is a JSON Pointer into the input or output:

```json
{
  "code": "invalid_input",
  "message": "the input does not match the shipment_eligibility contract, version 1",
  "violations": [
    { "path": "/origin_postal_prefix", "message": "must match the pattern ^[A-Z0-9]{1,5}$" },
    { "path": "/weight_grams", "message": "must be at least 1" }
  ]
}
```

Branch on `code`, never on `message`. Messages are for people and may change.
