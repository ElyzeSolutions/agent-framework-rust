//! Tests that the Python version does not have.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

mod allowed_tools;
#[expect(
    dead_code,
    reason = "the tests of the Python package use the rest of these helpers"
)]
#[path = "../common/answers.rs"]
mod answers;
mod calls;
mod completion_requests;
mod completion_services;
mod completion_streams;
#[expect(
    dead_code,
    reason = "the tests of the Python package use the rest of these helpers"
)]
#[path = "../common/completions.rs"]
mod completions;
mod confirmed_calls;
mod credentials;
#[path = "../common/decisions.rs"]
mod decisions;
mod decisions_api;
#[path = "../common/embeddings.rs"]
mod embeddings;
mod embeddings_api;
mod input;
#[path = "../common/media.rs"]
mod media;
mod media_clients;
mod offers;
mod other_service;
mod parallel_calls;
mod prompt_cache;
mod python_completions;
mod python_requests;
mod realtime;
mod realtime_events;
#[path = "../common/requests.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod requests;
mod response;
mod tools;
mod typed_answers;
mod vector_stores;
