//! What the tests of Microsoft do not check.
#![cfg(test)]

mod approvals;
mod commands;
#[path = "../common/fake.rs"]
mod fake;
#[cfg(unix)]
mod processes;
mod programs;
mod secrets;
mod trust;
