//! What the tests of Microsoft do not check: addresses, limits, stops, secrets, and two runs at the same time.
#![cfg(test)]

mod addresses;
#[path = "../common/listener.rs"]
mod listener;
mod runs;
#[path = "../common/service.rs"]
#[expect(dead_code, reason = "the other tests use more of it")]
mod service;
mod sign_ins;
mod trust;
