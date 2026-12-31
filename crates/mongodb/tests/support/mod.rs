//! A server of MongoDB that lives in the test. It speaks the real protocol, so the tests go through the real driver.
//!
//! It keeps each command, and it keeps the documents in memory. The store for Azure `DocumentDB` uses it too.

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "the numbers of the tests are small"
)]

pub mod expression;
pub mod order;
pub mod query;
pub mod server;
pub mod stages;
pub mod tables;

pub use server::{Fake, Trouble};
