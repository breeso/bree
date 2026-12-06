# Changelog

Bree follows [semantic versioning](https://semver.org). Until 1.0, a minor version (0.2, 0.3) may make breaking changes; they are listed here.

## 0.1.0

The first release, on crates.io as `bree-rules`, `bree-core`, `bree-macros`, `bree-server`, `bree-laravel` and `bree-cli`.

- Rules are Luau files exporting `Input` and `Output` types, with tests in `<name>.test.luau` and `invalid(field, message)` to reject input.
- `bree::rules!` type checks the rules and runs their tests at compile time, and generates Rust types from them.
- The engine evaluates each call in a fresh sandbox with step, memory and time limits, checking input and output against the rule's types.
- Every decision carries the rule's `digest` (its source) and `fingerprint` (its `Input` and `Output` types), in Rust, `bree run`, `bree serve` and the C ABI. `Decision` has a public `fingerprint` field, so code that builds a `Decision` by hand must set it.
- `Builder::on_decide`: a hook called after every successful decision with the rule, digest, fingerprint, input, output and duration, for decision logs. Redaction is left to the application.
- `Bundle::expected()` returns the rules an application was built with and their fingerprints as a `Manifest`, and `bree check --expect <manifest>` fails when a rules directory has a missing rule or changed types, so CI can check a rules change against a build before deploying it. See [Shipping rule changes](docs/shipping-rule-changes.md).
- Optional reloading from a directory, keeping the last good rules when a change fails. Reloads take turns, so two at once never install older files over newer ones.
- The `bree` command: `init`, `check`, `run` and `serve`. `check`, `run` and `serve` take `--max-steps`, `--max-memory-bytes` and `--timeout-ms`. `bree serve` runs at most `--max-concurrent` evaluations at once (default: the number of CPUs) and answers 503 `busy` after `--max-wait-ms` (default 500).
- Laravel Rust service provider, with `Bree::decide_async`, `decide_value_async` and `evaluate_async` for rules that should not block an async worker, and `BreeServiceProvider::configure` to change the engine's builder.
- The type checker refuses the globals the sandbox removes (`os`, `debug`, `print`, `loadstring`, `getfenv` and the rest), and a rule that passes a limit fails even if it catches the error with `pcall`. Error messages from rules are cut at 2 KB.
- Generated Rust no longer clashes when a field named `rule` holds a table, and refuses a type named `Rule`; generated Go names the rule in `rules.luau` `RulesRule` instead of clashing with the `Rules` bundle.
- A C ABI (`bree-ffi`, not published) for [bree-go](https://github.com/breeso/bree-go). `bree.h` defines `BREE_VERSION`, which callers compare with `bree_version()`.
