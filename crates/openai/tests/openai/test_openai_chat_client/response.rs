//! How the client reads an answer, one module for each topic.
//!
//! Python calls the parser of the client with one event. Here each test sends the event as the service does, and looks at the update
//! that a reader gets.

mod citations;
mod code_interpreter;
mod computer;
mod continuation;
mod errors;
mod finish_reason;
mod function_calls;
mod function_results;
mod ids_and_usage;
mod images;
mod logprobs;
mod mcp;
mod reasoning;
mod replay;
mod search;
mod search_citations;
mod served_model;
mod shell;
mod structured;
mod text;
