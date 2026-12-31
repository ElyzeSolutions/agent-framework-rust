//! The tests of the Python package `ag-ui`.
//!
//! Python reads attributes of objects. Here the helpers of `support` give everything as JSON, with the names that
//! Python uses, so a check reads the same in both languages.
#![cfg(test)]

#[path = "../../../types/tests/core/logs.rs"]
mod logs;
mod support;
mod test_a2ui;
mod test_ag_ui_client;
mod test_agent_wrapper_comprehensive;
mod test_approval_lifecycle;
mod test_approval_result_event;
mod test_approval_state;
mod test_confirm_changes_snapshot;
mod test_endpoint;
mod test_event_converters;
mod test_forwarded_props_in_metadata;
mod test_handoff_replay;
mod test_http_round_trip;
mod test_http_service;
mod test_message_adapters;
mod test_message_hygiene;
mod test_multi_turn;
mod test_predictive_state;
mod test_run;
mod test_run_common;
#[path = "golden/test_scenario_agentic_chat.rs"]
mod test_scenario_agentic_chat;
#[path = "golden/test_scenario_backend_tools.rs"]
mod test_scenario_backend_tools;
#[path = "golden/test_scenario_deterministic_state.rs"]
mod test_scenario_deterministic_state;
#[path = "golden/test_scenario_generative_ui_agent.rs"]
mod test_scenario_generative_ui_agent;
#[path = "golden/test_scenario_generative_ui_tool.rs"]
mod test_scenario_generative_ui_tool;
#[path = "golden/test_scenario_hitl.rs"]
mod test_scenario_hitl;
#[path = "golden/test_scenario_predictive_state.rs"]
mod test_scenario_predictive_state;
#[path = "golden/test_scenario_shared_state.rs"]
mod test_scenario_shared_state;
#[path = "golden/test_scenario_subgraphs.rs"]
mod test_scenario_subgraphs;
#[path = "golden/test_scenario_workflow.rs"]
mod test_scenario_workflow;
mod test_service_thread_id;
mod test_snapshot_session;
mod test_snapshots;
mod test_structured_output;
mod test_subgraphs_example_agent;
mod test_tooling;
mod test_types;
mod test_utils;
mod test_workflow_agent;
mod test_workflow_agent_tool_detection;
mod test_workflow_agent_tool_rejection;
mod test_workflow_run;
mod test_workflow_scope_ownership;
