//! Tests of .NET for behavior that no Python test covers: the embeddings of Microsoft.Extensions.AI, and the memory and the text search of
//! Microsoft Agent Framework. Each one keeps its name.
#![cfg(test)]

mod support;

mod binary_embedding_tests;
mod chat_history_memory_provider_tests;
mod configure_options_embedding_generator_tests;
mod distributed_caching_embedding_generator_test;
mod embedding_generation_options_tests;
mod embedding_generator_builder_tests;
mod embedding_generator_extensions_tests;
mod embedding_tests;
mod generated_embeddings_tests;
mod logging_embedding_generator_tests;
mod open_telemetry_embedding_generator_tests;
mod text_search_provider_tests;
mod use_delegate_embedding_generator_tests;
