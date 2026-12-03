# Contributing

## Setup

Requires Rust 1.99+, a C++ compiler (for the embedded Luau VM), and `bash`, `curl` and `unzip`.

```bash
cargo build --workspace
export BREE_LUAU_ANALYZE="$(bash scripts/install-luau.sh)"
```

The install script downloads Luau 0.748, the release Bree is pinned to, into `.tools/` and checks it against the checksums in the script. To move to a new Luau release, update `VERSION` and the three checksums in `scripts/install-luau.sh` together with `LUAU_VERSION` in `crates/bree/src/check.rs`, and the `mlua` version in `Cargo.toml` if its bundled Luau changes.

## Layout

| Path | |
| --- | --- |
| `crates/bree` | The engine: contracts, loading, checking, code generation and the sandboxed runtime |
| `crates/bree-cli` | The `bree` command |
| `crates/bree-server` | The HTTP API behind `bree serve` |
| `crates/bree-laravel` | The Laravel Rust service provider |
| `policies/` | `shipment_eligibility`, and `runaway`, which proves the limits work |
| `examples/laravel-rust` | A Laravel Rust application that evaluates in-process |
| `examples/getting-started` | The policy built in the getting-started guide |
| `examples/typed-but-wrong` | A policy that type checks and fails a fixture, on purpose |

Everything that evaluates a policy goes through `bree::Engine`. Keep it that way: a second evaluator would let the CLI, the integrations and the HTTP API drift apart.

## Before you push

CI runs these on every push and pull request (`.github/workflows/ci.yml`):

```bash
cargo build --workspace --locked
target/debug/bree check
target/debug/bree --policies examples/getting-started/policies check
target/debug/bree gen --check
target/debug/bree bindings --policy shipment_eligibility --lang rust --out examples/laravel-rust/src/shipment_eligibility.rs --check
cargo test --workspace --locked
```

The tests include three conformance suites that run every fixture through a different entry point: the Rust API (`crates/bree/tests/conformance.rs`), `bree run` (`crates/bree-cli/tests/conformance.rs`), and the generated bindings in the Laravel Rust example (`examples/laravel-rust/tests/typed.rs`). A change in behaviour shows up in all three.

## Changing policies or contracts

- After editing a contract, run `bree gen` and regenerate any bindings, and commit the generated files.
- Never edit a revision that has been active. Add a new one; see [Revisions](docs/revisions.md).
- Give every new rule a fixture, including its boundary (exactly at a limit, and one over).

## Docs

The docs in `docs/` quote real commands and real output. When a change alters what a command prints, update the docs that quote it. `examples/laravel-rust/tests/docs_rust_api.rs` compiles the example in `docs/rust.md`, so keep the two in step.

## Performance

`cargo run --release -p bree --example latency -- policies` prints the time per evaluation. Run it before and after a change to the runtime.
