# Shipping rule changes

An application built with `bree::rules!` or `bree-gen` can load its rules from a directory instead of its binary ([Reloading](reloading.md)). Then a change to a rule's logic, such as a new threshold or one more case, can go live without a new build of the application, as long as the rule keeps the `Input` and `Output` types the application was compiled with. A change to the types needs a new build: the application refuses it when it loads or reloads the rules.

This page is a pipeline that finds that out before the deploy rather than after: CI checks a rules change against the exact build that will load it, and only a change that build would accept is shipped.

## What needs a new build

| Change | Ships without a build? |
| --- | --- |
| A rule's logic, constants, comments or tests | Yes |
| A shared module a rule requires, if the rule's types stay the same | Yes |
| A new rule, evaluated by name | Yes |
| A new rule, called with generated types | No: the types are generated when the application builds |
| A field added, removed or renamed in `Input` or `Output`, or a type changed | No: the fingerprint changes and the application refuses the rule |
| A rule the application was built with, removed or renamed | No: the application refuses a directory without it |

## 1. Write the manifest when the application builds

The manifest lists the rules the application was compiled with and the fingerprint of each one's types. `RULES.expected()` returns it, and `to_json()` writes it out. The [Laravel Rust example](../examples/laravel-rust) does it in a Cargo example, which does not get in the way of `cargo run`:

```rust
// examples/bree-manifest.rs
fn main() {
    print!("{}", app::rules::RULES.expected().to_json());
}
```

```console
$ cargo run --example bree-manifest > bree-manifest.json
$ cat bree-manifest.json
{
  "bree": "0.1.0",
  "rules": [
    {
      "name": "shipment_eligibility",
      "fingerprint": "fb3be3b30efe8eea"
    }
  ]
}
```

In a crate without a library, put the same `main` in `src/bin/bree-manifest.rs` and run it with `cargo run --bin bree-manifest`. In Go, the generated bundle has the same method:

```go
// cmd/bree-manifest/main.go
func main() {
	json.NewEncoder(os.Stdout).Encode(rules.Rules.Expected())
}
```

Write the manifest in the same CI job that builds the application, and keep it with the build: next to the binary, or as an artifact of the release. It describes that build only. A manifest from another commit can pass a change the deployed binary would refuse.

## 2. Check a change against it

`bree check --expect` type checks the rules and runs their tests as usual, then compares them with the manifest:

```console
$ bree --rules rules check --expect bree-manifest.json
ok   shipment_eligibility  8 tests passed

1 rule, 8 tests passed

ok   bree-manifest.json: every rule the application was built with is here, with the same types
```

It exits 1 if a test fails, or if a rule the application was built with is missing or has different types:

```text
rules/shipment_eligibility.luau: changed its Input or Output types since this application was built (fingerprint fb3be3b30efe8eea became 31deeb87bf170b3d); rebuild the application to use them
FAIL bree-manifest.json: the application would refuse these rules (1 problem)
```

A rule the manifest does not list is reported and allowed: the application loads it, and can evaluate it by name.

```text
new  gift_wrap: the application was not built with it, so it can only evaluate it by name
```

`--json` adds the comparison to the report as `expect`, with its own `ok`, `problems` and `new`. Run `bree check --expect` with the same version of Bree the application was built with; the manifest records it, and `bree check` notes when they differ, since another version may compute fingerprints differently.

## 3. Deploy the directory in one step

The application hashes its rules directory every interval and loads it once the hash changes. If you copy files into it one at a time, a reload can read a directory that is half old and half new. Bree uses those rules only if they type check and pass their tests, so a partial copy is usually refused and the finished copy picked up a moment later, but a half copy that happens to pass would serve until the copy finishes.

Copy the new rules beside the old ones and switch in one step instead. Point `BREE_RULES` at a symbolic link, and replace the link:

```bash
cp -r rules /srv/app/rules-$(git rev-parse --short HEAD)
ln -sfn /srv/app/rules-$(git rev-parse --short HEAD) /srv/app/rules.next
mv -T /srv/app/rules.next /srv/app/rules
```

On Linux, `mv -T` replaces the link in a single rename, so a reload sees either the old directory or the new one.

## 4. Watch it go live

Each application logs what its reload did ([Seeing what happened](reloading.md#seeing-what-happened)): `bree: loaded shipment_eligibility` with the new digest, or the reason it kept the previous rules. A refused change also shows in `Engine::last_reload_error`, and in `bree serve`'s `/v1/health`. Alert on it, since the application keeps working with the rules it had.

Every decision names the source that made it (`digest`) and the types it was made under (`fingerprint`). Keep both in your decision log, through [`Builder::on_decide`](rust.md#keeping-a-decision-log) for example, and each decision traces back to a commit of the rules.

To roll back, point the link at the previous directory again. The previous rules passed the same checks when they shipped, so the application loads them at once.
