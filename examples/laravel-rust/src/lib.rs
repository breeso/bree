//! A Laravel Rust application that asks Bree whether a parcel can ship.

mod app;
pub mod handlers;
pub mod routes;
pub mod testing;

/// The rules in `rules/`, type checked and tested when this crate compiles.
pub mod rules {
    bree::rules!("rules");
}

pub use app::{configure, create};
