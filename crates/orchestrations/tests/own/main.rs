//! Own tests: behavior that only this library has, or that Microsoft does not test.
#![cfg(test)]

#[path = "../common/mod.rs"]
mod common;
mod concurrent;
mod group_chat;
mod handoff;
mod helpers;
mod magentic;
mod person;
mod sequential;
mod turns;
