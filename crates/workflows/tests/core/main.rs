//! Tests of Microsoft Agent Framework for Python. Each one keeps its name.
#![cfg(test)]

mod agents;
mod helpers;
mod logs;
mod test_agent_executor;
mod test_agent_run_event_typing;
mod test_agent_utils;
mod test_checkpoint;
mod test_checkpoint_decode;
mod test_checkpoint_encode;
mod test_checkpoint_storage_conformance;
mod test_checkpoint_unrestricted_pickle;
mod test_checkpoint_validation;
mod test_edge;
mod test_executor;
mod test_full_conversation;
mod test_function_executor;
mod test_functional_workflow;
mod test_output_designation;
mod test_output_executors_contract;
mod test_request_info_and_response;
mod test_request_info_event_rehydrate;
mod test_request_info_mixin;
mod test_runner;
mod test_serialization;
mod test_state;
mod test_strict_mode_event_labeling;
mod test_sub_workflow;
mod test_typing_utils;
mod test_validation;
mod test_workflow;
mod test_workflow_builder;
mod test_workflow_context;
mod test_workflow_event_factories;
mod test_workflow_states;
mod test_workflow_status;
