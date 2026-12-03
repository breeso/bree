-- Globals Bree adds to every rule and module.

-- A whole number. A field declared as `integer` only accepts whole numbers
-- between -2^53 and 2^53, and becomes `i64` in Rust and `int64` in Go.
export type integer = number

-- Reject the input. The decision fails with `invalid_input`, and the caller
-- sees `field` and `message`.
declare function invalid(field: string, message: string): never
