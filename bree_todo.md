# Bree to-do

Work found while running Bree inside a real Laravel Rust application (three rule sets: lead
scoring, spam scoring, sales tax), plus the items still open from the 2026-12-03 audit. Each
item was checked against `main` on 2026-12-06 unless it says otherwise.

## Release 0.1.0

1. **Publish to crates.io.** Commit `0323ffa` (facade crate renamed `bree-rules`, `[lib] name
   = "bree"`) is committed locally and not pushed. Steps:
   - run `cargo login` in your own terminal (this machine has no crates.io token);
   - publish with `cargo publish --workspace`;
   - push `main`, then tag `v0.1.0`;
   - set up trusted publishing for each crate (`.github/workflows/release.yml`, environment
     `release`).

   Applications pinned to a Git commit can then depend on `bree = { package = "bree-rules",
   version = "0.1" }`. The dependency key must stay `bree`, because the macro output refers
   to `::bree`.
2. **bree.so:** local `main` holds the matching commit `d9831e8` and is behind origin. Rebase
   it onto `origin/main` before pushing.

## Needed by applications using Bree

3. [x] **Put the fingerprint on `Decision`.** Done: `Decision::fingerprint` in Rust, the C ABI, bree-go, `bree run` and `bree serve`. `Decision` has `rule`, `digest` and `output`, but
   not the type fingerprint the rule was evaluated against. An application that logs
   decisions can record which revision answered (`digest`) but not which contract version.
   - Add `fingerprint: String` to `Decision` in `crates/bree-core/src/engine.rs`, filled from
     the loaded rule's info.
   - Mention it in the CHANGELOG. Adding a public field breaks anyone who builds a `Decision`
     by hand, which is allowed before 1.0.
4. [x] **Check a rules directory against a release before shipping it.** Done: `Bundle::expected()` returns a `Manifest` (`to_json`/`from_json`), bree-go has `Bundle.Expected()`, `bree check --expect <manifest>` fails on a missing rule or changed types and reports new ones, the Laravel Rust example writes its manifest with `cargo run --example bree-manifest` (checked in CI), and `docs/shipping-rule-changes.md` describes the pipeline. Reloading
   (`BREE_RULES`) refuses a rule whose types changed, but only once the files reach the
   running application. Nothing lets CI ask, before deploying, "would this directory be
   accepted by the binary we built?".
   - `bree::rules!` should be able to write out the names and fingerprints the bundle was
     compiled with, for example `RULES.expected()` serialized to JSON, or a
     `bree-fingerprints.json` file emitted at build time.
   - `bree check --expect <file>` should fail when a rule's fingerprint differs from it, or
     when a rule is missing.
   - Document a "logic-only change" pipeline built on it in `docs/`.
5. [x] **Async-friendly evaluation in the Laravel adapter.** Done: `Bree::decide_async`, `decide_value_async` and `evaluate_async` in bree-laravel, on `laravel::task::spawn_blocking`. Not in core, which stays free of an async runtime; `docs/rust.md` shows the `tokio::task::spawn_blocking` call for other async hosts. `Engine::decide` is synchronous and
   runs Luau on the calling thread, so a Laravel Rust handler evaluating a rule blocks its
   async worker for up to the time limit.
   - Add `decide_async`, or an extension in `bree-laravel`, that runs the evaluation on
     `spawn_blocking`.
   - Say in the docs when each one fits: the plain call for short rules, the async one for
     heavy rules or traffic spikes.
6. [x] **Decision hook (nice to have).** Done: `Builder::on_decide` with `DecideEvent` (rule, digest, fingerprint, input, output, duration); `BreeServiceProvider::configure` reaches the builder from Laravel Rust. No log table yet. Every application that keeps a decision log writes the
   same wrapper: time the call, serialize input and output, redact, then store.
   - An `on_decide` hook on the `Builder` (rule, digest, fingerprint, input, output,
     duration), like `on_reload`, would let the Laravel provider offer an optional log
     table.
   - Redaction stays with the application.

## Open from the 2026-12-03 audit

7. [x] **Reload race.** Done: a reload mutex covers read, check, load and swap, and the stamp is taken from the files actually loaded. Test: `concurrent_reloads_take_turns`. `Inner::reload` loads outside any lock and then writes the snapshot. A
   background reload and an `Engine::reload` call can overlap, and the one that finishes
   last wins even if it read older files.
   - Hold a reload mutex for the whole check, load and swap.
   - Or compare stamps before swapping, and skip the swap if a newer snapshot is already
     installed.
   - Add a test that runs two reloads at once.
8. [x] **`bree serve` has no concurrency cap.** Done: a semaphore, `--max-concurrent` (default: CPUs) and `--max-wait-ms` (default 500), then 503 `busy` with `Retry-After`. There is no limit in `crates/bree-server`, so a
   burst of requests can run many sandboxes at once. Add a limit with a sensible default and
   a `--max-concurrent` flag.
9. [x] **CLI has no limit flags.** Done: `--max-steps`, `--max-memory-bytes`, `--timeout-ms` on `check`, `run` and `serve`. `check`, `run` and `serve` always use `Limits::default()`. Add
   flags for steps, memory and time, matching the builder.
10. [x] **Go `Engine.Close` is not safe to call concurrently.** Done: `sync.Once` around stopping the loop and freeing under the write lock; `TestCloseIsSafeConcurrentlyAndDuringReloads` under `go test -race`. In `bree-go/bree.go:199`, `Close`
    reads and clears `e.stop` before taking `e.mu`, so two `Close` calls, or a `Close` during
    a reload, can close the channel twice. Guard all of it with the mutex or a `sync.Once`.
11. [x] **No issue templates.** Done in both repositories. `.github/` holds only `workflows`. Add a bug report form, a
    feature request form, and `config.yml` pointing security reports to SECURITY.md.
12. [x] **bree-go has no SECURITY.md.** Done. Copy the policy from `bree`.
13. [x] **Not re-checked since the audit:** Done, except prebuilt or non-Linux `libbree`, which stays a documented limitation (bree-go README and reference).
    - [x] generated names can collide (`Rule` in Rust, `rules.luau` in Go): an inline type
      that would be `Rule` becomes `InputRule`; a declared type named `Rule`, or named like a
      rule in the folder beside it, is reported; Go names the rule in `rules.luau` `RulesRule`;
    - [x] no tests try to escape the sandbox: `crates/bree-core/tests/sandbox.rs`. Found and
      fixed: a rule could catch a limit error with `pcall` and still return a decision; the type
      checker accepted `os`, `print` and the other removed globals; rule error messages had no
      size limit (now 2 KB);
    - [ ] bree-go builds on Linux only, and there is no prebuilt `libbree`: not done, left as a
      documented limitation (needs release builds per platform);
    - [x] the Go side has no check that the library and header versions match: `bree.h` defines
      `BREE_VERSION`; bree-go compares it with `bree_version()` at init and `Open`,
      `GenerateGo` and bree-gen refuse to run on a mismatch.
