//! The tests of the Python package `openai`.
#![cfg(test)]

#[path = "../common/requests.rs"]
mod requests;
mod test_injected_client_model;
mod test_openai_chat_client;
mod test_openai_chat_client_azure;
mod test_openai_shared;
