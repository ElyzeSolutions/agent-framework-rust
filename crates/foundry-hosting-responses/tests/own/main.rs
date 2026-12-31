//! Behavior of the Responses hosts that the tests of Python and .NET do not name for them.
#![cfg(test)]

#[path = "../support/mod.rs"]
#[expect(
    unused_imports,
    clippy::needless_pass_by_value,
    reason = "the other tests of this crate use the rest"
)]
mod support;

mod every_host;
mod turns;
