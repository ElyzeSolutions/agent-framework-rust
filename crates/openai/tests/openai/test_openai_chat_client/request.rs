//! What the client sends, one module for each topic.
//!
//! Python calls private functions of the client. Here each test prepares or sends a request, and looks at what the service would get.

mod approvals;
mod cache;
mod computer;
mod construction;
mod contents;
mod files;
mod format;
mod format_schema;
mod function_calls;
mod mcp;
mod options;
mod reasoning;
mod reasoning_groups;
mod search;
mod search_reasoning;
mod shell;
mod shell_output;
mod tool_choice;
mod tools;
mod tools_hosted;
