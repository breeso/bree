# Typed, but wrong

This is `shipment_eligibility` revision r1 with one character changed:

```diff
-	if input.weight_grams > limit.max_weight_grams then
+	if input.weight_grams >= limit.max_weight_grams then
```

The Luau type checker accepts it, because comparing two integers is well typed. The `at_weight_limit` fixture rejects it, because a 30,000 g parcel on a 30,000 g service should still ship:

```console
$ bree --policies examples/typed-but-wrong/policies check
error[fixture] shipment_eligibility@r1 examples/typed-but-wrong/policies/shipment_eligibility/revisions/r1/fixtures/at_weight_limit.json: fixture `at_weight_limit`: expected output {"eligible":true,"reason":"eligible"} but the policy returned {"eligible":false,"reason":"overweight"}
checked 1 policy, 1 revision: 5 fixtures passed, 1 failed; types: luau-analyze (.tools/luau-0.748/luau-analyze)
FAILED: 1 error
```

Types tell you the policy returns a valid `Output`. Only fixtures tell you it returns the right one. See [What each check guarantees](../../docs/guarantees.md).

`crates/bree/tests/typed_but_wrong.rs` runs this check in CI.
