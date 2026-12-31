//! Behavior of the server that Python has no test for.
#![cfg(test)]

#[path = "../common/mod.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod common;
mod server;
mod tool;
mod web;
mod workflow;
