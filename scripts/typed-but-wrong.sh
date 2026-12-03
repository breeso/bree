#!/usr/bin/env bash
# examples/typed-but-wrong holds a rule that type checks but fails one of
# its tests. Building the crate must fail, and the compile error must name
# the failing test, its line, and both values.
set -uo pipefail

cd "$(dirname "$0")/../examples/typed-but-wrong"
output=$(cargo build --locked --color never 2>&1)
status=$?

if [ "$status" -eq 0 ]; then
  echo "examples/typed-but-wrong built, but its rule fails a test, so it must not." >&2
  exit 1
fi

expected=(
  'error: rules/shipment_eligibility.test.luau:29: test "a parcel exactly at the weight limit ships" failed'
  'expected { eligible = true, reason = "eligible" }'
  'got { eligible = false, reason = "overweight" }'
)
for line in "${expected[@]}"; do
  if ! grep -qF -- "$line" <<<"$output"; then
    echo "The build failed, but without this line in its output:" >&2
    echo "  $line" >&2
    echo "Output:" >&2
    echo "$output" >&2
    exit 1
  fi
done

echo "examples/typed-but-wrong fails to compile, as it should:"
grep -A2 -F -- "${expected[0]}" <<<"$output"
