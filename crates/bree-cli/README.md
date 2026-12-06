# bree-cli

The `bree` command for [Bree](https://bree.so): business rules in Luau, type checked and tested.

```bash
cargo install bree-cli
bree init     # an example rule, its tests, and editor types in rules/
bree check    # type check the rules and run the tests
echo '{"order_total_cents": 8000, "country": "CA"}' | bree run free_shipping
bree serve    # the rules over HTTP, for languages that cannot embed the engine
```

Requires Rust 1.99 or newer and a C++ compiler. The first install builds Luau from source and takes a few minutes.

[The bree command](https://bree.so/docs/cli/) · [Getting started](https://bree.so/docs/getting-started/) · [Source](https://github.com/breeso/bree) · MIT licensed
