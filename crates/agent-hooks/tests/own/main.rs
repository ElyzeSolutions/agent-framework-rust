//! Tests of what only this version promises: runs that end early, hooks that hang, calls at the same time, and limits.
#![cfg(test)]

mod each_call;
mod ends;
#[path = "../common/guards.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod guards;
mod limits;
mod rounds;
#[path = "../common/runs.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod runs;
mod tools;
