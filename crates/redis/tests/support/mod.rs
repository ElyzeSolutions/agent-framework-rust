//! A Redis server that lives in the test. It speaks the real protocol, so the tests go through the real driver.
//!
//! It keeps each command, and it knows the part of Redis Search that this crate uses. A form that it does not know is an error, so a
//! change of a query shows in the tests.

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::float_cmp,
    reason = "the numbers of the tests are small, and an index compares exact numbers"
)]

pub mod data;
pub mod engine;
pub mod index;
pub mod memory;
pub mod query;
pub mod server;
pub mod talk;
pub mod wire;

pub use server::Fake;
