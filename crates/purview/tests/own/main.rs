//! Our own tests of the policy check: hostile input, failures, and what nobody may see.
#![cfg(test)]

#[expect(dead_code, reason = "The other test programs use more of it.")]
#[path = "../support/mod.rs"]
mod support;

mod client;
mod contents;
mod failures;
mod streams;
mod tenants;
