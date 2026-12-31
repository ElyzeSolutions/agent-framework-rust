//! The tests of the Python package `ag-ui`.
//!
//! Python reads attributes of objects. Here the helpers of `support` give everything as JSON, with the names that
//! Python uses, so a check reads the same in both languages.
#![cfg(test)]

#[path = "../../../types/tests/core/logs.rs"]
mod logs;
mod support;
mod test_agent_wrapper_comprehensive;
mod test_approval_lifecycle;
mod test_approval_state;
mod test_message_adapters;
mod test_predictive_state;
mod test_run;
mod test_run_common;
mod test_service_thread_id;
mod test_snapshot_session;
mod test_snapshots;
mod test_tooling;
mod test_types;
mod test_utils;
