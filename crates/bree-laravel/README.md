# bree-laravel

[Bree](https://bree.so) for [Laravel Rust](https://crates.io/crates/laravel-rust): a service provider that loads Luau business rules when the application boots and evaluates them in-process.

```toml
[dependencies]
bree-rules = "0.1"
bree-laravel = "0.1"
```

```rust
providers.add(bree_laravel::BreeServiceProvider::new(&rules::RULES));
```

The application refuses to start if a rule fails its type check or tests. Handlers take `Inject<Bree>`, and `error_response` turns input a rule rejects into a 422 naming each field.

[Laravel Rust guide](https://bree.so/docs/laravel-rust/) · [Example application](https://github.com/breeso/bree/tree/main/examples/laravel-rust) · MIT licensed
