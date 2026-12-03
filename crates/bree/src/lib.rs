//! Business rules in Luau, type checked and tested when your Rust
//! application compiles, and evaluated in a sandbox.
//!
//! Write a rule in `rules/free_shipping.luau`:
//!
//! ```lua
//! export type Input = { order_total_cents: integer, country: "CA" | "US" }
//! export type Output = { free: boolean }
//!
//! local THRESHOLD_CENTS = { CA = 7500, US = 5000 }
//!
//! return function(input: Input): Output
//!     return { free = input.order_total_cents >= THRESHOLD_CENTS[input.country] }
//! end
//! ```
//!
//! Then call it with types generated from the Luau:
//!
//! ```ignore
//! mod rules {
//!     bree::rules!("rules");
//! }
//!
//! use rules::free_shipping::{self, Country, Input};
//!
//! let engine = bree::Engine::embedded(&rules::RULES)?;
//! let decision = free_shipping::decide(&engine, &Input { order_total_cents: 8_000, country: Country::Ca })?;
//! assert!(decision.output.free);
//! ```
//!
//! [`rules!`] type checks the rules and runs their tests while the crate
//! compiles: a type error or a failed test fails `cargo build`, and so does
//! Rust code that uses a field the rule no longer has.

pub use bree_core::*;
pub use bree_macros::rules;
/// Re-exported for the code [`rules!`] generates.
pub use serde;
/// Re-exported for the code [`rules!`] generates.
pub use serde_json;
