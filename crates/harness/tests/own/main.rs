//! Tests that only the Rust version has.
#![cfg(test)]

mod approval;
mod approval_input;
#[path = "../core/background.rs"]
mod background;
mod background_agents;
mod border;
mod checks;
mod looping;
mod names;
mod outside;
mod patterns;
mod reference;
#[path = "../core/support.rs"]
#[expect(dead_code, reason = "this test program uses a part of it")]
mod support;
#[path = "../core/talk.rs"]
mod talk;
mod todo_storage;
mod together;
