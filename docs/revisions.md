# Revisions

A revision is one version of a policy's code. Each policy has one active revision, named in its `policy.json`, and every decision says which revision made it and gives that revision's digest. Changing a rule means adding a revision and activating it. The applications that call the policy keep running, and they don't need a rebuild.

## Change a rule

This is the change this repository makes between r1 and r2 of `shipment_eligibility`: express parcels over 20 kg are now overweight, whatever the carrier allows.

1. Copy the current revision and change the rule:

   ```bash
   cp -r policies/shipment_eligibility/revisions/r1 policies/shipment_eligibility/revisions/r2
   ```

   ```lua
   local EXPRESS_MAX_GRAMS = 20000

   if input.service == "express" and input.weight_grams > EXPRESS_MAX_GRAMS then
   	return { eligible = false, reason = "overweight" }
   end
   ```

2. Update the fixtures the rule changes. `express_heavy` (22 kg, express) expected `eligible` in r1 and expects `overweight` in r2.

3. Check it. `bree check` checks every revision, including ones that are not active:

   ```console
   $ bree check
   checked 2 policies, 3 revisions: 16 fixtures passed, 0 failed; types: luau-analyze (...)
   ok
   ```

4. Activate it:

   ```console
   $ bree activate shipment_eligibility r2
   shipment_eligibility: r1 -> r2 (sha256:1c7a21be4031bad7e6f0dcc3005034d448b53860fe200eaa1303b2784e507bc9)
   ```

   `bree activate` checks the revision first (contract, types and fixtures) and changes nothing if it fails. It then writes `active_revision` to `policy.json` by writing a new file and renaming it over the old one, so a reader never sees a half-written file.

The [Laravel Rust example](laravel-rust.md) was running throughout. The same request, before and after, with no rebuild or restart:

```console
$ curl -s -X POST http://127.0.0.1:8000/api/shipments/eligibility -H 'Content-Type: application/json' \
    -d '{"origin_postal_prefix":"M5V","destination_postal_prefix":"H2X","weight_grams":22000,"service":"express","service_limits":[{"service":"express","max_weight_grams":30000,"origin_prefixes":["M"],"destination_prefixes":["H","M"]}]}'
{"eligible":true,"reason":"eligible","revision":"r1"}

$ bree activate shipment_eligibility r2

$ curl ... (the same request)
{"eligible":false,"reason":"overweight","revision":"r2"}
```

To roll back, activate the old revision again: `bree activate shipment_eligibility r1`.

## How running applications notice

An engine opened with a reload interval (1 second by default in `bree serve` and Laravel Rust) checks the policy directory on a background thread. When a file's size or modification time changes, it loads the whole directory again and switches to it in one step. Evaluations never wait for the check.

If the new files do not load, for example because a revision is half-copied or a fixture is invalid JSON, the engine keeps serving what it had and records the problem. `bree serve` reports it as `last_reload_error` in `GET /v1/health`.

| Where | Setting |
| --- | --- |
| `bree serve` | `--reload-interval-ms <ms>`, default 1000. `0` loads once. |
| Laravel Rust | `BREE_RELOAD_INTERVAL_MS`, default 1000. `0` loads once. |
| Rust API | `EngineOptions { reload_interval: Some(Duration::from_secs(1)) }`. `None` loads once. |

## Distributing policies

The policy directory is the artifact. Keep it in version control, review changes to it like code, and run `bree check` in CI.

To deploy, put the directory where your applications read it (`BREE_POLICIES`): a Git checkout, a synced directory, or a layer in your container image. When you copy files into a directory that applications are reading, copy the new revision first and `policy.json` last. A load that sees a half-copied revision fails as a whole and the engine keeps the old policies, then the next check loads the complete set.

If your applications only read policies at startup (reload interval `0`), a restart picks up the change. A restart is still not a rebuild.

## Breaking changes

Applications built with generated bindings pin the contract version they were built against. A revision that implements the same contract version can replace another freely. A revision that implements a new version cannot, because callers would read an output shaped differently from what they were compiled for.

So a breaking change is a new contract version, never an edit to an existing one:

1. Add `contracts/v2/` with the new schemas and run `bree gen`.
2. Add a revision that says `{ "contract": 2 }` in its `revision.json`, with fixtures, and run `bree check`.
3. Regenerate the bindings in each application with `bree bindings --contract 2` and update the code that uses them.
4. Activate the revision, explicitly allowing the contract change:

   ```bash
   bree activate shipment_eligibility r3 --allow-contract-change
   ```

   Without the flag, `bree activate` refuses:

   ```text
   r3 implements contract v2 but the active revision r2 implements v1. Clients pin a contract version, so this is a breaking change: deploy clients for v2 first, then pass --allow-contract-change
   ```

Bree serves one active revision per policy, so it cannot serve v1 and v2 callers at the same time. Between deploying v2 applications and activating the v2 revision, or the other way round, callers built for the other version get `contract_mismatch` (HTTP 409). That error is stable and safe to handle (retry, or fall back), but it is a window you have to plan for. Keep it short by deploying applications and activating the revision together.

The HTTP API also lets a caller ask for a specific revision with `"revision"` in the request body, which is useful for testing a revision before activating it.
