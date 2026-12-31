//! Tests that Microsoft does not have.
#![cfg(test)]

mod checkpoints;
mod journal;
mod memory;
mod python_documents;
mod rest;
mod saving;
#[path = "../support/mod.rs"]
#[expect(dead_code, reason = "each test program uses another part of the fake")]
mod support;
mod sweep;
#[cfg(feature = "vectors")]
mod vectors;
mod walls;
