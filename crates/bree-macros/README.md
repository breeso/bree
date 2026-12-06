# bree-macros

The `bree::rules!` macro for [Bree](https://bree.so). It type checks the Luau rules in a directory and runs their tests while your crate compiles, and generates Rust types for each rule's `Input` and `Output`.

Depend on [`bree-rules`](https://crates.io/crates/bree-rules), which re-exports this macro as `bree::rules!`; the generated code refers to `::bree`.

[Documentation](https://bree.so/docs/rust/) · [Source](https://github.com/breeso/bree) · MIT licensed
