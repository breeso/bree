-- Globals Bree adds to test files (`*.test.luau`).

export type Expectation<T> = {
	-- Passes when the value is exactly `expected` (`==`).
	toBe: (expected: T) -> (),
	-- Passes when the value has the same contents as `expected`.
	toEqual: (expected: T) -> (),
	-- Passes when the function rejects its input with `invalid(field, ...)`.
	toBeInvalid: (field: string) -> (),
}

-- Declare a test. `bree check` and `cargo build` run every test.
declare function test(name: string, body: () -> ()): ()

-- Start an expectation about a value.
declare function expect<T>(value: T): Expectation<T>
