//! Tests of Microsoft Agent Framework for Python. Each one keeps its name.
#![cfg(test)]

#[path = "../common/mod.rs"]
mod common;
mod helpers;
mod test_checkpoint_types;
mod test_concurrent;
mod test_group_chat;
mod test_handoff;
mod test_magentic;
mod test_orchestration_intermediate_vs_terminal;
mod test_orchestration_request_info;
mod test_sequential;
