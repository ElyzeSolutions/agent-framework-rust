//! Points that the tests of Python and .NET do not have.
#![cfg(test)]

#[path = "../common/mod.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod common;
mod hostile;
mod life;
#[cfg(feature = "wasm")]
mod real;
