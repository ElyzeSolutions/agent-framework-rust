//! Tests of rules that .NET does not have: no save replaces the work of somebody else, and what the requests look like.
#![cfg(test)]

mod emulator;
mod requests;
mod saves;
#[path = "../support/mod.rs"]
#[expect(dead_code, reason = "each test program uses another part of the fake")]
mod support;
