//! A Laravel Rust application that asks Bree whether a parcel can ship.

mod app;
pub mod handlers;
pub mod routes;
pub mod shipment_eligibility;

pub use app::{configure, create};
