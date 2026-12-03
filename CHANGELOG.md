# Changelog

Bree follows [semantic versioning](https://semver.org). Until 1.0, a minor version (0.2, 0.3) may make breaking changes; they are listed here.

## 0.1.0

The first release, on crates.io as `bree-rules`, `bree-core`, `bree-macros`, `bree-server`, `bree-laravel` and `bree-cli`.

- Rules are Luau files exporting `Input` and `Output` types, with tests in `<name>.test.luau` and `invalid(field, message)` to reject input.
- `bree::rules!` type checks the rules and runs their tests at compile time, and generates Rust types from them.
- The engine evaluates each call in a fresh sandbox with step, memory and time limits, checking input and output against the rule's types.
- Optional reloading from a directory, keeping the last good rules when a change fails.
- The `bree` command: `init`, `check`, `run` and `serve`.
- Laravel Rust service provider.
- A C ABI (`bree-ffi`, not published) for [bree-go](https://github.com/breeso/bree-go).
