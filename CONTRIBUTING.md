# Contributing

## Setup

Requires Rust 1.99+ and a C++ compiler. The Luau VM (through `mlua`) and the Luau type checker (the `luau-analysis` crates) build from source, so there is nothing else to install.

```bash
cargo build --workspace
cargo test --workspace
```

## Layout

| Path | |
| --- | --- |
| `crates/bree-core` | The engine: loading, type checking, tests, types, code generation and the sandboxed runtime |
| `crates/bree` | The crate applications depend on: `bree-core` plus the `rules!` macro |
| `crates/bree-macros` | `bree::rules!` |
| `crates/bree-cli` | The `bree` command |
| `crates/bree-server` | The HTTP API behind `bree serve` |
| `crates/bree-laravel` | The Laravel Rust service provider |
| `crates/bree-ffi` | A C ABI over the engine, built as `libbree.a` for [bree-go](https://github.com/breeso/bree-go) |
| `examples/laravel-rust` | A Laravel Rust application with the `shipment_eligibility` rule |
| `examples/typed-but-wrong` | A rule that type checks and fails a test, on purpose; outside the workspace |

Everything that evaluates a rule goes through `bree_core::Engine`: the macro's checks, the CLI, the server, Laravel Rust and, through `bree-ffi`, Go. Keep it that way: a second evaluator would let them drift apart.

## Before you push

CI runs these on every push and pull request (`.github/workflows/ci.yml`):

```bash
cargo fmt --all --check
cargo build --workspace --locked
target/debug/bree --rules examples/laravel-rust/rules check
target/debug/bree --rules crates/bree/tests/rules check
cargo run --locked -q -p bree-example-laravel-rust --example bree-manifest > target/bree-manifest.json
target/debug/bree --rules examples/laravel-rust/rules check --expect target/bree-manifest.json
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
bash scripts/typed-but-wrong.sh
```

`scripts/typed-but-wrong.sh` builds `examples/typed-but-wrong` and passes only if the build fails with the expected test failure: it is the proof that a wrong rule does not compile.

## Changing the C ABI

`crates/bree-ffi/include/bree.h` is the contract with bree-go, which keeps a copy in `include/bree.h`. When you change a function in `crates/bree-ffi/src/lib.rs`, update the header, the tests in `crates/bree-ffi/tests/ffi.rs`, and the copy in bree-go. `scripts/libbree.sh` builds the library cgo links:

```bash
export CGO_LDFLAGS="-L$(bash scripts/libbree.sh)"
```

It needs `objcopy` and builds for Linux only, for now.

## Changing the example rules

bree-go's tests and Laravel Go example use copies of `examples/laravel-rust/rules/shipment_eligibility*.luau`, and its CI fails when they differ. Change them in both repositories together.

## Docs

The docs in `docs/` quote real commands and real output. When a change alters what a command prints or an error says, update the docs that quote it. Run the [actuallyreadme](https://github.com/mpge/actuallyreadme) checker on `README.md` and `docs/` before you push docs changes.

## Performance

`cargo run --release -p bree --example latency` prints the time per evaluation, with and without background reloads. Run it before and after a change to the runtime, and update [The runtime](docs/runtime.md#cost) if the numbers move.

## Releasing

1. Update the version in `Cargo.toml` (`[workspace.package]` and `[workspace.dependencies]`) and add the release to `CHANGELOG.md`.
2. Commit, then tag and push: `git tag v0.1.1 && git push origin v0.1.1`.
3. `.github/workflows/release.yml` tests the workspace and publishes every crate to crates.io, in dependency order, through trusted publishing.

The facade crate is published as `bree-rules` because the name `bree` on crates.io belongs to an unrelated crate; its library name is still `bree`. `bree-ffi` and the examples are not published.
