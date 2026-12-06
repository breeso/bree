# bree-core

The engine behind [Bree](https://bree.so): it loads Luau business rules, type checks them with Luau's own checker, runs their tests, generates Rust and Go types from them, and evaluates them in a sandbox with step, memory and time limits.

Applications depend on [`bree-rules`](https://crates.io/crates/bree-rules), which re-exports this crate and adds the `bree::rules!` macro. Use `bree-core` directly only to build tools on the engine.

[Documentation](https://bree.so/docs/) · [Source](https://github.com/breeso/bree) · MIT licensed
