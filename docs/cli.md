# The bree command

```text
bree [--policies <dir>] <command>
```

Every command reads the policy directory given by `--policies`, or the `BREE_POLICIES` environment variable, or `policies` in the current directory. A directory with no policies in it is an error, so a wrong path fails instead of checking nothing.

Exit status is 0 on success and 1 on any error, with the reason on standard error, except where a command says otherwise below.

## bree check

Validate contracts, generated types, Luau types and fixtures. Exits with 1 on any error.

| Option | |
| --- | --- |
| `--policy <name>` | Only check this policy |
| `--revision <id>` | Only check this revision of `--policy` |
| `--luau-analyze <path>` | The Luau checker. Default: `BREE_LUAU_ANALYZE`, then `luau-analyze` on `PATH` |
| `--skip-typecheck` | Skip Luau type checking. Reported as a warning, never as a pass |
| `--json` | Print the report as JSON |

Each finding names its stage: `load`, `contract`, `generated`, `types` or `fixture`. [What each check guarantees](guarantees.md) explains them.

```console
$ bree check
checked 2 policies, 3 revisions: 16 fixtures passed, 0 failed; types: luau-analyze (.tools/luau-0.748/luau-analyze)
ok
```

With `--json`:

```json
{
  "policies": ["runaway", "shipment_eligibility"],
  "revisions_checked": 3,
  "fixtures_passed": 16,
  "fixtures_failed": 0,
  "typecheck": "luau-analyze (.tools/luau-0.748/luau-analyze)",
  "findings": []
}
```

Each finding has `severity` (`error` or `warning`), `stage`, `policy`, `revision`, `path`, `line` and `message`.

## bree gen

Regenerate the `types.luau` module of every contract.

| Option | |
| --- | --- |
| `--check` | Write nothing. List the stale files and exit with 1 if there are any |

## bree bindings

Generate typed Rust or Go bindings for one contract.

| Option | |
| --- | --- |
| `--policy <name>` | Required. The policy whose contract to generate |
| `--lang rust\|go` | Required |
| `--contract <version>` | Default: the newest contract version |
| `--package <name>` | The Go package name. Default `contract` |
| `--out <file>` | Write to this file instead of standard output |
| `--check` | With `--out`: write nothing, and exit with 1 if the file is out of date |

```bash
bree bindings --policy shipment_eligibility --lang rust --out src/shipment_eligibility.rs
bree bindings --policy shipment_eligibility --lang go --package shipment --out shipment/contract.go
```

## bree run

Evaluate a policy once and print the result as JSON.

| Option | |
| --- | --- |
| `<policy>` | The policy to evaluate |
| `--input <file>` | Input JSON file, or `-` for standard input. Default `-` |
| `--revision <id>` | Evaluate this revision instead of the active one |
| `--contract-version <n>` | Fail with `contract_mismatch` unless the revision implements this version |

Exits with 0 and prints `{ policy, contract_version, revision, revision_digest, output }` when the policy made a decision. Exits with 2 and prints `{ "error": { code, message, violations } }` when evaluation failed. Exit status 1 means `bree` itself could not run, such as when the policy directory does not load.

```console
$ echo '{"mode":"spin"}' | bree run runaway
{
  "error": {
    "code": "execution_limit_exceeded",
    "message": "the policy ran past its limit of 100000 steps"
  }
}
$ echo $?
2
```

## bree activate

Make a revision the active one, after checking it.

| Option | |
| --- | --- |
| `<policy> <revision>` | The policy and the revision to activate |
| `--allow-contract-change` | Allow a revision that implements a different contract version than the active one |
| `--luau-analyze <path>`, `--skip-typecheck` | As for `bree check` |

The revision must pass `bree check` (contract, types and fixtures), or nothing changes. See [Revisions](revisions.md).

## bree serve

Serve the [HTTP API](http-api.md).

| Option | |
| --- | --- |
| `--addr <host:port>` | Default `127.0.0.1:7171`, or `BREE_ADDR` |
| `--reload-interval-ms <ms>` | How often to look for policy changes. Default 1000; `0` loads once |

## bree policies

Print every loaded policy as JSON: its active revision and digest, its contract version, and the revisions and contract versions it has.
