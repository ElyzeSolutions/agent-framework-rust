//! Tests of .NET for behavior that no Python test covers. Each one keeps its name.
#![cfg(test)]

mod aggregating_executor_tests;
mod checkpoint_resume_tests;
mod dynamic_request_port_tests;
mod edge_runner_tests;
#[path = "../common/evaluations.rs"]
mod evaluations;
mod executor_route_generator_tests;
mod external_response_port_correlation_tests;
mod helpers;
mod in_process_executor_events_tests;
mod in_process_state_tests;
mod json_serialization_tests;
mod message_merger_tests;
mod observability_tests;
mod output_tag_tests;
mod portable_value_tests;
mod route_builder_tests;
mod sample_smoke_test;
mod state_manager_tests;
mod workflow_builder_tests;
mod workflow_evaluation_tests;
mod workflow_feature_usage_tests;
mod workflow_run_activity_stop_tests;
mod workflow_session_tests;
mod workflow_visualizer_tests;
