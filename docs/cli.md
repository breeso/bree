# The bree command

```bash
cargo install bree-cli
```

Every command takes `--rules <dir>` (or `BREE_RULES`), the rules directory, which defaults to `rules`.

`check`, `run` and `serve` also take the [limits](runtime.md#limits) of one evaluation, the same three the Rust `Builder::limits` sets. Tests run under them too:

| Option | Default | |
| --- | --- | --- |
| `--max-steps <n>` | `1000000` | steps one evaluation may take (roughly, loop iterations and calls) |
| `--max-memory-bytes <bytes>` | `16777216` | memory one evaluation may allocate |
| `--timeout-ms <ms>` | `1000` | wall-clock time one evaluation may take |

## `bree init`

Starts a rules directory:

```console
$ bree init
wrote   rules/bree.d.luau
wrote   rules/free_shipping.luau
wrote   rules/free_shipping.test.luau

Next: bree check
```

`bree.d.luau` declares Bree's globals (`int`, `invalid`, `test`, `expect`) for your editor ([Editor setup](editors.md)). The example rule and its tests are only written into a directory with no `.luau` files yet. Run `bree init` again after upgrading Bree to refresh `bree.d.luau`; it never overwrites your own files.

## `bree check`

Type checks every rule, module and test in strict mode, then runs every test:

```console
$ bree check
ok   free_shipping  3 tests passed

1 rule, 3 tests passed
```

Exits 0 when everything passes and 1 otherwise, so it fits in CI and pre-commit hooks. Problems print as `file:line: message`:

```text
rules/free_shipping.test.luau:5: test "US orders ship free from $50" failed
    expected { free = true }
         got { free = false }

FAIL free_shipping  1 of 3 tests failed

1 rule: 2 tests passed, 1 failed
```

`--json` prints the same report for tools: `ok`, every `rule` with its file, digest and fingerprint, every `problem`, and every `test` with its result:

```json
{
  "ok": false,
  "rules": [
    { "name": "free_shipping", "file": "rules/free_shipping.luau", "digest": "sha256:f7c9611f...", "fingerprint": "ef6a9cd84918712d" }
  ],
  "problems": [],
  "tests": [
    { "file": "rules/free_shipping.test.luau", "name": "US orders ship free from $50", "passed": false, "failure": { "line": 5, "message": "expected { free = true }\n     got { free = false }" } }
  ]
}
```

### `--expect <manifest>`

Also checks the rules against the manifest of an application build: the rules it was compiled with and the fingerprint of each one's types. It fails when a rule the application was built with is missing or has different `Input` or `Output` types, since the application would refuse the directory. Rules the manifest does not list are reported and allowed.

```console
$ bree --rules rules check --expect bree-manifest.json
ok   shipment_eligibility  8 tests passed

1 rule, 8 tests passed

ok   bree-manifest.json: every rule the application was built with is here, with the same types
```

With `--json`, the report gains an `expect` object with `file`, `bree`, `ok`, `problems` and `new`. [Shipping rule changes](shipping-rule-changes.md) shows how to write the manifest and where the check fits in a deploy.

## `bree run <rule>`

Evaluates a rule once and prints the decision. The input is read from standard input, or from a file with `--input`:

```console
$ echo '{"order_total_cents": 8000, "country": "CA"}' | bree run free_shipping
{
  "rule": "free_shipping",
  "digest": "sha256:f7c9611f58d4f678cfc0ae1b74b66a9f69e51dc05aad015e1f54b18e5917855c",
  "fingerprint": "ef6a9cd84918712d",
  "output": {
    "free": true
  }
}
```

| Exit | |
| --- | --- |
| 0 | a decision |
| 2 | no decision: the [error](runtime.md#errors) is printed as JSON on standard output |
| 1 | the rules did not load, or the input could not be read |

## `bree serve`

Serves the [HTTP API](http-api.md), and picks up changes to the rules as they pass their checks:

```console
$ bree serve --addr 127.0.0.1:7171 --reload-ms 1000
bree 0.1.0 serving 1 rule from rules on http://127.0.0.1:7171
```

`--max-concurrent` caps how many evaluations run at once (the number of CPUs by default), and `--max-wait-ms` how long a request waits for one to finish before it gets 503 (500 by default). The [HTTP API](http-api.md) page lists every option.
