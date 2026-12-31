//! What the tests of Microsoft do not cover: the platforms, broken and hostile answers, long answers, the prompt cache and secrets.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

mod allowed_tools;
#[path = "../common/answers.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod answers;
mod aws;
mod cache;
mod calls;
#[path = "../common/live.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod live;
mod long_streams;
mod pauses;
#[path = "../common/requests.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod requests;
mod secrets;
mod streams;
mod tools;
