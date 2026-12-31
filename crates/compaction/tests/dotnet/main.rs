//! Tests of Microsoft Agent Framework for .NET that have no test with the same meaning in Python. Each one keeps its name.
//!
//! The numbers and the settings are those of Python: a limit counts messages, and it counts the system message too.
#![cfg(test)]

#[path = "../support/client.rs"]
mod client;
mod compaction_message_index_tests;
mod compaction_provider_tests;
mod compaction_triggers_tests;
mod context_window_compaction_strategy_tests;
mod message_counting_chat_reducer_tests;
mod pipeline_compaction_strategy_tests;
mod sliding_window_compaction_strategy_tests;
mod summarization_compaction_strategy_tests;
mod summarizing_chat_reducer_tests;
mod talk;
mod tool_result_compaction_strategy_tests;
mod truncation_compaction_strategy_tests;
