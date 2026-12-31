//! The client of the OpenAI Responses API for Agent Framework for Rust.
//!
//! - `client`: the client, its settings, and one call.
//! - `request`: messages and options become the body of a request.
//! - `response`: the body of an answer, or its events, become an answer of the framework.

pub mod client;
pub mod request;
pub mod response;
