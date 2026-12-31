#![expect(
    clippy::needless_pass_by_value,
    reason = "a test writes `json!` in place"
)]

mod actions;
mod agents;
mod graph;
mod json;
mod parse;
mod state;
mod tables;
mod texts;
mod values;
