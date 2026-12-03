# The HTTP API

`bree serve` puts the engine behind a small JSON API, for applications written in a language that cannot embed it, such as PHP, Node or Python. Rust applications should [embed the engine](rust.md) instead. A Go client that embeds it is being built.

The server evaluates with the same engine as everything else, so a request gets the same input and output validation, limits and error codes as `bree run`.

## Run it

```bash
bree serve --policies policies --addr 127.0.0.1:7171
```

| Option | Environment | Default | |
| --- | --- | --- | --- |
| `--addr` | `BREE_ADDR` | `127.0.0.1:7171` | Address to listen on |
| `--policies` | `BREE_POLICIES` | `policies` | The policy directory |
| `--reload-interval-ms` | | `1000` | How often to look for policy changes; `0` loads once |

The server has no authentication and no TLS. Keep it on localhost or a private network, next to the applications that call it.

## Evaluate

`POST /v1/policies/{policy}/evaluate`

```bash
curl -s -X POST http://127.0.0.1:7171/v1/policies/shipment_eligibility/evaluate \
  -H 'Content-Type: application/json' \
  -d '{"input":{"origin_postal_prefix":"M5V","destination_postal_prefix":"H2X","weight_grams":2500,"service":"standard","service_limits":[{"service":"standard","max_weight_grams":30000,"origin_prefixes":["M","K"],"destination_prefixes":["H","M","K"]}]}}'
```

```http
HTTP/1.1 200 OK
content-type: application/json

{"policy":"shipment_eligibility","contract_version":1,"revision":"r1","revision_digest":"sha256:f68b32a9ef47dc9410297280db90ab5ffe7543f61038d62891442716fb671e71","output":{"eligible":true,"reason":"eligible"}}
```

The request body:

| Field | Required | |
| --- | --- | --- |
| `input` | Yes | The policy's input, as its contract describes |
| `revision` | No | Evaluate this revision instead of the active one |
| `contract_version` | No | Fail with `contract_mismatch` unless the evaluated revision implements this version. Send it when your code was written against one version |

Any other field is rejected with `invalid_request`, so a typo such as `"inptu"` fails loudly.

The response:

| Field | |
| --- | --- |
| `policy` | The policy name |
| `contract_version` | The contract version the revision implements |
| `revision` | The revision that decided |
| `revision_digest` | `sha256:` hash of that revision's code and contract |
| `output` | The decision, as the output contract describes |

Asking for a revision and a contract version:

```bash
curl -s -X POST http://127.0.0.1:7171/v1/policies/shipment_eligibility/evaluate \
  -H 'Content-Type: application/json' \
  -d '{"revision":"r2","contract_version":1,"input":{"origin_postal_prefix":"M5V","destination_postal_prefix":"H2X","weight_grams":22000,"service":"express","service_limits":[{"service":"express","max_weight_grams":30000,"origin_prefixes":["M"],"destination_prefixes":["H","M"]}]}}'
```

```json
{"policy":"shipment_eligibility","contract_version":1,"revision":"r2","revision_digest":"sha256:1c7a21be4031bad7e6f0dcc3005034d448b53860fe200eaa1303b2784e507bc9","output":{"eligible":false,"reason":"overweight"}}
```

## Errors

Every error has the same shape, with a status that follows from its code:

```json
{"error":{"code":"execution_limit_exceeded","message":"the policy ran past its limit of 100000 steps"}}
```

| Status | Code | Example |
| --- | --- | --- |
| 400 | `invalid_request` | `` {"error":{"code":"invalid_request","message":"the body must be JSON like {\"input\": {...}}: unknown field `inptu`, expected one of `input`, `revision`, `contract_version` at line 1 column 8"}} `` |
| 404 | `policy_not_found` | `` {"error":{"code":"policy_not_found","message":"no policy named `nope` is loaded"}} `` |
| 404 | `revision_not_found` | `` {"error":{"code":"revision_not_found","message":"policy `runaway` has no revision `r9`"}} `` |
| 404 | `not_found` | `{"error":{"code":"not_found","message":"no such endpoint; the API lives under /v1"}}` |
| 409 | `contract_mismatch` | `` {"error":{"code":"contract_mismatch","message":"the caller expects contract version 2, but revision r1 of `shipment_eligibility` implements version 1"}} `` |
| 422 | `invalid_input` | See below |
| 500 | `invalid_output`, `policy_error` | The policy is broken. Fix it and add a fixture |
| 500 | `execution_limit_exceeded` | `{"error":{"code":"execution_limit_exceeded","message":"the policy ran past its limit of 100000 steps"}}` |
| 500 | `memory_limit_exceeded` | `{"error":{"code":"memory_limit_exceeded","message":"the policy tried to use more than 4194304 bytes of memory"}}` |

`invalid_input` and `invalid_output` list every violation, each with a JSON Pointer:

```json
{"error":{"code":"invalid_input","message":"the input does not match the shipment_eligibility contract, version 1","violations":[{"path":"/origin_postal_prefix","message":"must match the pattern ^[A-Z0-9]{1,5}$"},{"path":"/weight_grams","message":"must be at least 1"},{"path":"/service","message":"must be one of: standard, express, overnight"}]}}
```

A 200 is a decision, including a decision that says no. Anything else means no decision was made. Branch on `code`; `message` is for people and may change. [The runtime](runtime.md#errors) describes each code.

## Other endpoints

`GET /v1/health`

```json
{"status":"ok","bree":"0.1.0","last_reload_error":null}
```

`last_reload_error` is the reason the last policy reload was refused, if it was. The server keeps serving the policies it had.

`GET /v1/policies` lists every loaded policy, and `GET /v1/policies/{policy}` describes one:

```json
{"name":"shipment_eligibility","active_revision":"r1","active_revision_digest":"sha256:f68b32a9ef47dc9410297280db90ab5ffe7543f61038d62891442716fb671e71","contract_version":1,"revisions":["r1","r2"],"contract_versions":[1]}
```

## Versioning

Every route lives under `/v1`, and any other path answers `not_found`.
