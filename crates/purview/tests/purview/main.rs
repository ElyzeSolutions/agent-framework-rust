//! The tests of the Python package `agent-framework-purview`.
#![cfg(test)]

#[path = "../support/mod.rs"]
mod support;

mod durable;
mod test_cache;
mod test_chat_middleware;
mod test_exceptions;
mod test_middleware;
mod test_processor;
mod test_purview_client;
mod test_purview_models;
mod test_settings;
