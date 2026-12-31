//! Tests that do not come from Microsoft.
#![cfg(test)]

mod formula;
mod http;
mod samples;
#[expect(
    dead_code,
    unused_imports,
    unused_macros,
    reason = "these tests use only a part of it"
)]
#[path = "../support/mod.rs"]
mod support;
mod texts;
