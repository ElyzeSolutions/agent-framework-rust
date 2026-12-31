//! Points that the tests of Python do not have.
#![cfg(test)]

#[path = "../common/mod.rs"]
mod common;
mod limits;
#[cfg(feature = "pool")]
mod real;
mod runtime;
mod stubs;
