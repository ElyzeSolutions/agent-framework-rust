//! The tests of .NET that no Python test covers.
#![cfg(test)]

mod agent_session_extensions_tests;
#[path = "../foundry_hosting/flows.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod flows;
mod foundry_agent_session_store_tests;
mod foundry_hosted_agent_registration_tests;
mod foundry_json_checkpoint_store_tests;
mod foundry_state_store_local_fallback_tests;
mod hosted_workflow_checkpointing_health_check_tests;
#[path = "../foundry_hosting/recorder.rs"]
mod recorder;
#[path = "../foundry_hosting/request.rs"]
mod request;
