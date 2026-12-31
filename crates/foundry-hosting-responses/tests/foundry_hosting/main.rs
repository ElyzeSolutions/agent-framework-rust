//! The tests of the Python package `foundry_hosting` that only the Responses protocol can answer.
#![cfg(test)]

#[path = "../support/mod.rs"]
#[expect(
    unused_imports,
    clippy::needless_pass_by_value,
    reason = "the other tests of this crate use the rest"
)]
mod support;

mod test_host_options;
