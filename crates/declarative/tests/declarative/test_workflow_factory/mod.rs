#![expect(
    clippy::needless_pass_by_value,
    reason = "a test writes `json!` in place"
)]

mod build;
mod environment;
mod execution;
mod files;
mod inputs;
mod messages;
mod registry;
