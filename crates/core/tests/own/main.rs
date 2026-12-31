//! Tests of the contracts that have no counterpart in the Python version.
#![cfg(test)]

mod agent;
mod compaction;
mod confirm;
mod decisions;
mod detached;
mod events;
mod exposed_tools;
mod facts;
mod history;
mod late;
mod log_text;
#[path = "../core/test_types/logs.rs"]
mod logs;
mod middleware;
mod options;
mod owner;
mod progress;
mod session;
mod shared;
mod stream;
mod stream_end;
mod tool;
mod tool_arguments;
mod tool_results;
mod tool_span;
mod tool_unions;
mod trace_context;
mod vectors;
