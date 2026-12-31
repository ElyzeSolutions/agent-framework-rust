//! `packages/openai/tests/openai/test_openai_chat_completion_client.py`, one module for each topic.
//!
//! Python calls private functions of the client. Here each test prepares or sends a request, or gives the answer of a service.

mod answers;
mod cache;
mod calls;
mod construction;
mod contents;
mod endings;
mod errors;
mod hooks;
mod messages;
mod names;
mod null_delta;
mod options;
mod reasoning;
mod refusals;
mod results;
mod tools;
mod usage;
